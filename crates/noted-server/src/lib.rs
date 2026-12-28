//! The web dashboard and the sync API of `noted` (`docs/DESIGN.md` §5.6, §7.1 and §10).
//!
//! The store API is synchronous; handlers reach it through [`AppState::blocking`] (D19).

#![forbid(unsafe_code)]

pub mod api;
pub mod app;
pub mod assets;
pub mod auth;
pub mod config;
pub mod events;
pub mod guard;
pub mod render;

/// The pages of §10.2, one module per group of routes.
pub mod pages {
    pub mod activity;
    pub mod blobs;
    pub mod board;
    pub mod dag;
    pub mod files;
    pub mod graph;
    pub mod item;
    pub mod item_edit;
    pub mod items;
    pub mod labels;
    pub mod layout;
    pub mod login;
    pub mod parent_tree;
    pub mod preview;
    pub mod repositories;
    pub mod search;
    pub mod stage_edit;
    pub mod stages;
    pub mod sync;
    pub mod todos;
    pub mod tree;
    pub mod workflows;
}

use std::net::SocketAddr;

use noted_core::Store;

pub use app::{AppState, router};
pub use auth::{BearerAuth, CsrfForm, SignedIn};
pub use config::ServerConfig;
pub use render::{RenderCtx, render_markdown};

/// What `noted serve` needs to start.
#[derive(Debug, Clone)]
pub struct ServeConfig {
    /// The store to serve.
    pub store: Store,
    /// The address to bind, already chosen by the precedence flag > config file > default
    /// ([`config::DEFAULT_BIND`]). Port 0 lets the system choose.
    pub bind: String,
    /// The server configuration file (§10.1).
    pub config: ServerConfig,
    /// Extra `Host` names from `--allow-host`, added to `config.allow_hosts`.
    pub allow_hosts: Vec<String>,
    /// Open the dashboard in the browser once the server listens.
    pub open_browser: bool,
}

/// A server that is bound and serving.
#[derive(Debug)]
pub struct RunningServer {
    addr: SocketAddr,
    base_url: Option<String>,
    stop: tokio_util::sync::CancellationToken,
    finished: tokio::sync::oneshot::Receiver<anyhow::Result<()>>,
}

impl RunningServer {
    /// The address the server listens on; with port 0 in the configuration, the real port.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// The configured HTTPS origin, or the local HTTP listener when serving locally.
    pub fn url(&self) -> String {
        self.base_url
            .clone()
            .unwrap_or_else(|| format!("http://{}", self.addr))
    }

    /// Stops the server as on SIGTERM (§10.1) and waits until it has ended.
    pub async fn shutdown(self) -> anyhow::Result<()> {
        self.stop.cancel();
        self.wait().await
    }

    /// Waits until the server ends by itself (a signal or an error).
    pub async fn wait(mut self) -> anyhow::Result<()> {
        (&mut self.finished).await?
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

struct DashboardListener {
    // Fields drop in declaration order: close the listening fd before waking SSE.
    socket: tokio::net::TcpListener,
    _streams_end: tokio_util::sync::DropGuard,
}

impl axum::serve::Listener for DashboardListener {
    type Io = tokio::net::TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        axum::serve::Listener::accept(&mut self.socket).await
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.socket.local_addr()
    }
}

/// Checks the configuration, binds and starts serving; returns once the socket listens.
/// Refuses a non-loopback bind without users (D18).
pub async fn start(cfg: ServeConfig) -> anyhow::Result<RunningServer> {
    let (state, listener, browser) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let addr = app::resolve_bind(&cfg.bind)?;
        let state = AppState::for_addr(&cfg, addr)?;
        let listener = std::net::TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        Ok((state, listener, cfg.open_browser))
    })
    .await??;
    let addr = listener.local_addr()?;
    let stop = state.stop();
    let shutdown = stop.clone();
    let base_url = state.config().base_url.clone();
    // Own the connection tasks. On grace expiry dropping this runtime closes
    // sockets even for clients stalled in a header, upload or response body.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (done, finished) = tokio::sync::oneshot::channel();
    std::thread::Builder::new().name("noted-http".into()).spawn(move || {
        let session_state = state.clone();
        let result = runtime.block_on(async move {
            use std::future::IntoFuture;
            let listener = DashboardListener { socket: tokio::net::TcpListener::from_std(listener)?, _streams_end: state.streams_end().drop_guard() };
            let serving = axum::serve(listener, router(state)).with_graceful_shutdown(shutdown.clone().cancelled_owned()).into_future();
            tokio::pin!(serving);
            tokio::select! {
                result = &mut serving => result?,
                () = shutdown.cancelled() => {
                    if let Ok(result) = tokio::time::timeout(noted_core::limits::SHUTDOWN_GRACE, serving).await { result?; }
                }
            }
            Ok(())
        });
        runtime.shutdown_background();
        let released = session_state.auth().release_sessions();
        let _ = done.send(result.and(released.map_err(Into::into)));
    })?;
    let server = RunningServer {
        addr,
        base_url,
        stop,
        finished,
    };
    tracing::info!("listening on {addr}");
    if browser {
        let url = server.url();
        tokio::task::spawn_blocking(move || open::that_detached(url)).await??;
    }
    Ok(server)
}

/// [`start`], then serves until Ctrl-C or SIGTERM and shuts down as §10.1 says.
pub async fn serve(cfg: ServeConfig) -> anyhow::Result<()> {
    #[cfg(unix)]
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    #[cfg(unix)]
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    #[cfg(unix)]
    let mut signal = async || {
        tokio::select! { _ = term.recv() => (), _ = interrupt.recv() => () }
    };
    #[cfg(not(unix))]
    let signal = || async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let server = start(cfg).await?;
    let stop = server.stop.clone();
    let wait = server.wait();
    tokio::pin!(wait);
    tokio::select! { result = &mut wait => return result, () = signal() => stop.cancel() }
    tokio::select! { result = wait => result, () = signal() => std::process::exit(0) }
}
