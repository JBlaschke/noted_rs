//! The web dashboard and the sync API of `noted` (`docs/DESIGN.md` §5.6, §7.1 and §10).
//!
//! The store API is synchronous; handlers reach it through [`AppState::blocking`] (D19).

#![forbid(unsafe_code)]
// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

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
    pub mod blobs;
    pub mod item;
    pub mod layout;
    pub mod login;
    pub mod search;
    pub mod sync;
    pub mod todos;
    pub mod tree;
    pub mod workflows;
}

use std::net::SocketAddr;

use noted_core::Store;

pub use app::{AppState, router};
pub use auth::{CsrfForm, SignedIn};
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
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl RunningServer {
    /// The address the server listens on; with port 0 in the configuration, the real port.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// The base URL for clients on this machine, for example `http://127.0.0.1:7890`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Stops the server as on SIGTERM (§10.1) and waits until it has ended.
    pub async fn shutdown(self) -> anyhow::Result<()> {
        todo!()
    }

    /// Waits until the server ends by itself (a signal or an error).
    pub async fn wait(self) -> anyhow::Result<()> {
        todo!()
    }
}

/// Checks the configuration, binds and starts serving; returns once the socket listens.
/// Refuses a non-loopback bind without users (D18).
pub async fn start(cfg: ServeConfig) -> anyhow::Result<RunningServer> {
    todo!()
}

/// [`start`], then serves until Ctrl-C or SIGTERM and shuts down as §10.1 says.
pub async fn serve(cfg: ServeConfig) -> anyhow::Result<()> {
    todo!()
}
