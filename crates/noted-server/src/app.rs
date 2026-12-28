//! The shared state of all handlers and the router with every route of §7.1 and §10.2.

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex, mpsc};

use axum::Router;
use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use noted_archive::Fetch;
use noted_core::{Change, DocKind, Index, Store, StoreError, limits};
use noted_sync::{Remote, SyncError};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::config::ServerConfig;
use crate::pages::{
    blobs, board, files, item, item_edit, items, labels, login, parent_tree, preview, repositories,
    search, stage_edit, stages, sync, todos, tree, workflows,
};
use crate::{ServeConfig, api, assets, events};

/// The state every handler gets. Cheap to clone.
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
    pub(crate) upload_cleanup: api::UploadCleanup,
    auth: Arc<crate::auth::Auth>,
    remote: Option<Arc<dyn Remote + Send + Sync>>,
    fetcher: Arc<dyn Fetch>,
}

struct Inner {
    store: Store,
    name: Arc<str>,
    uploads: Arc<tokio::sync::Semaphore>,
    config: ServerConfig,
    hosts: Vec<String>,
    origin: Option<axum::http::uri::Authority>,
    loopback: bool,
    configured_remote: bool,
    index: Arc<Mutex<CachedIndex>>,
    pending: Mutex<Option<mpsc::Receiver<Change>>>,
    events: broadcast::Sender<Change>,
    seq: Mutex<u64>,
    stop: CancellationToken,
    streams_end: CancellationToken,
}

struct CachedIndex {
    seq: u64,
    index: Arc<Index>,
}

impl CachedIndex {
    // A scan or a racing read can already include some of this journal page.
    // A missing entry may still be present in the list of unreadable files.
    fn needs_item(&self, change: &Change) -> bool {
        if change.path.kind() != DocKind::Item {
            return false;
        }
        if let Some(entry) = change.path.item_id().and_then(|id| self.index.get(&id)) {
            return Some(entry.hash) != change.hash;
        }
        change.hash.is_some()
            || self
                .index
                .unreadable()
                .iter()
                .any(|bad| bad.path == change.path)
    }

    fn refresh(&mut self, store: &Store) -> Result<(), StoreError> {
        let head = store.plan_head()?;
        while self.seq < head {
            let page = store.changes_since(self.seq, limits::MAX_CHANGE_PAGE)?;
            self.apply_page(store, page.changes)?;
        }
        Ok(())
    }

    fn apply_page(&mut self, store: &Store, changes: Vec<Change>) -> Result<(), StoreError> {
        for change in changes {
            if self.needs_item(&change) {
                Arc::make_mut(&mut self.index).apply(store, &change)?;
            }
            self.seq = change.seq;
        }
        Ok(())
    }
    // Applying an older journal page can scan files from a newer write.
    fn snapshot_at_head(&self, store: &Store) -> Result<Option<(Arc<Index>, u64)>, StoreError> {
        Ok((self.seq == store.plan_head()?).then(|| (self.index.clone(), self.seq)))
    }
}

fn verified_snapshot(
    mut attempt: impl FnMut() -> Result<Option<(Arc<Index>, u64)>, StoreError>,
) -> Result<(Arc<Index>, u64), StoreError> {
    for _ in 0..limits::MAX_PLAN_ATTEMPTS {
        if let Some(pair) = attempt()? {
            return Ok(pair);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::WouldBlock,
        "store changed while refreshing the index; retry",
    )
    .into())
}

impl AppState {
    /// Checks the configuration (D18: a non-loopback bind needs users), builds the index and
    /// loads the sessions. Subscribes before indexing; no runtime or listener is required.
    pub fn new(cfg: &ServeConfig) -> anyhow::Result<AppState> {
        Self::for_addr(cfg, resolve_bind(&cfg.bind)?)
    }

    pub(crate) fn for_addr(cfg: &ServeConfig, addr: SocketAddr) -> anyhow::Result<Self> {
        let loopback = addr.ip().is_loopback();
        cfg.config.validate()?;
        let mut hosts = cfg.config.allow_hosts.clone();
        hosts.extend(cfg.allow_hosts.clone());
        let bind = crate::guard::authority(&cfg.bind)
            .ok_or_else(|| anyhow::anyhow!("invalid bind address"))?;
        hosts.push(bind.host().to_owned());
        let origin = cfg
            .config
            .base_url
            .as_deref()
            .map(|base| {
                crate::guard::https_authority(base).ok_or_else(|| {
                    anyhow::anyhow!("base_url must be an HTTPS origin; omit it to serve local HTTP")
                })
            })
            .transpose()?;
        let public_origin = origin
            .as_ref()
            .is_some_and(|a| !crate::guard::local_authority(a.as_str()));
        anyhow::ensure!(
            hosts.iter().all(|h| crate::guard::authority(h).is_some()),
            "invalid allowed Host name"
        );
        let local =
            loopback && !public_origin && hosts.iter().all(|h| crate::guard::local_authority(h));
        anyhow::ensure!(
            local || !cfg.config.users.is_empty(),
            "non-local service requires a [[users]] entry in server.toml; configure a password with `noted server hash-password`"
        );
        anyhow::ensure!(
            local || public_origin,
            "non-local service requires a public HTTPS base_url and a TLS reverse proxy"
        );
        let store = &cfg.store;
        let auth =
            crate::auth::Auth::load(store.state_dir().join("sessions.json"), &cfg.config.users)?;
        let configured_remote = noted_core::config::LocalConfig::load(store.dir())?
            .remote
            .is_some();
        // Subscribe before either snapshot. A write racing the index scan is queued.
        let pending = store.subscribe();
        anyhow::ensure!(
            !matches!(pending.try_recv(), Err(mpsc::TryRecvError::Disconnected)),
            "could not subscribe to store changes"
        );
        let seq = store.plan_head()?;
        let name = store.config()?.name.into();
        let index = Index::build(store)?;
        let mut config = cfg.config.clone();
        config.base_url = origin.as_ref().map(|a| format!("https://{a}"));
        Ok(Self {
            upload_cleanup: api::UploadCleanup::start()?,
            auth: Arc::new(auth),
            inner: Arc::new(Inner {
                store: store.clone(),
                name,
                uploads: Arc::new(tokio::sync::Semaphore::new(limits::MAX_BLOB_UPLOADS)),
                config,
                origin,
                hosts,
                loopback,
                configured_remote,
                index: Arc::new(Mutex::new(CachedIndex {
                    seq,
                    index: Arc::new(index),
                })),
                pending: Mutex::new(Some(pending)),
                events: broadcast::channel(limits::MAX_CHANGE_PAGE).0,
                seq: Mutex::new(seq),
                stop: CancellationToken::new(),
                streams_end: CancellationToken::new(),
            }),
            remote: None,
            fetcher: Arc::new(noted_archive::HttpFetcher::new()),
        })
    }

    pub(crate) fn auth(&self) -> &crate::auth::Auth {
        &self.auth
    }
    pub(crate) fn upload_slot(
        &self,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, tokio::sync::TryAcquireError> {
        self.inner.uploads.clone().try_acquire_owned()
    }
    pub(crate) fn loopback(&self) -> bool {
        self.inner.loopback
    }
    pub(crate) fn hosts(&self) -> &[String] {
        &self.inner.hosts
    }
    pub(crate) fn origin(&self) -> Option<&axum::http::uri::Authority> {
        self.inner.origin.as_ref()
    }
    pub(crate) fn stop(&self) -> CancellationToken {
        self.inner.stop.clone()
    }
    pub(crate) fn streams_end(&self) -> CancellationToken {
        self.inner.streams_end.clone()
    }
    pub(crate) fn changes(&self) -> (u64, broadcast::Receiver<Change>) {
        // Capture the initial sequence and subscribe between two publications.
        let head = self.inner.seq.lock().expect("feed lock");
        (*head, self.inner.events.subscribe())
    }

    fn start_feed(&self) {
        let Some(rx) = self.inner.pending.lock().expect("subscription lock").take() else {
            return;
        };
        let weak = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            loop {
                let result = rx.recv_timeout(limits::RECONCILE_DEBOUNCE);
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                if inner.stop.is_cancelled() {
                    break;
                }
                let first = match result {
                    Ok(change) => change,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        inner.stop.cancel();
                        break;
                    }
                };
                let changes: Vec<_> = std::iter::once(first)
                    .chain(rx.try_iter())
                    .take(limits::MAX_CHANGE_PAGE)
                    .collect();
                let mut head = inner.seq.lock().expect("feed lock");
                for c in changes {
                    if c.seq > *head {
                        *head = c.seq;
                        let _ = inner.events.send(c);
                    }
                }
            }
        });
    }

    /// The store. Call it only inside [`AppState::blocking`].
    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    /// The server configuration.
    pub fn config(&self) -> &ServerConfig {
        &self.inner.config
    }

    /// Returns a snapshot including every write accepted before this call.
    pub async fn index(&self) -> Result<Arc<Index>, StoreError> {
        let store = self.store().clone();
        let cache = self.inner.index.clone();
        tokio::task::spawn_blocking(move || {
            let mut cache = cache.lock().expect("index lock");
            cache.refresh(&store)?;
            Ok(cache.index.clone())
        })
        .await
        .expect("index worker exited unexpectedly")
    }

    /// Returns a verified cache snapshot, or `WouldBlock` if the journal keeps advancing.
    pub async fn index_at_head(&self) -> Result<(Arc<Index>, u64), StoreError> {
        let store = self.store().clone();
        let cache = self.inner.index.clone();
        tokio::task::spawn_blocking(move || {
            verified_snapshot(|| {
                let mut cache = cache.lock().expect("index lock");
                cache.refresh(&store)?;
                cache.snapshot_at_head(&store)
            })
        })
        .await
        .expect("index worker exited unexpectedly")
    }

    /// Runs `f` with the store and the current index on a blocking thread (D19).
    pub async fn blocking<T, F>(&self, f: F) -> T
    where
        F: FnOnce(&Store, &Index) -> T + Send + 'static,
        T: Send + 'static,
    {
        // Started blocking jobs can outlive the HTTP runtime. Leave session
        // ownership with the server unless the caller explicitly needs it.
        let store = self.store().clone();
        let index = self.inner.index.clone();
        tokio::task::spawn_blocking(move || {
            let snapshot = index.lock().expect("index lock").index.clone();
            f(&store, &snapshot)
        })
        .await
        .expect("blocking handler exited unexpectedly")
    }

    /// Store identity and navigation available in the dashboard frame.
    pub fn dashboard(&self) -> crate::pages::layout::Dashboard {
        crate::pages::layout::Dashboard {
            name: self.inner.name.clone(),
            has_remote: self.has_remote(),
        }
    }

    /// Whether the served store has a remote; decides whether the Sync pages exist.
    pub fn has_remote(&self) -> bool {
        self.remote.is_some() || self.inner.configured_remote
    }

    /// The remote of the served store, for the Sync page.
    pub fn remote(&self) -> Result<Arc<dyn Remote + Send + Sync>, SyncError> {
        self.remote_resolver()(self.store())
    }

    /// Resolves the upstream inside a store job without retaining session ownership.
    pub(crate) fn remote_resolver(
        &self,
    ) -> impl FnOnce(&Store) -> Result<Arc<dyn Remote + Send + Sync>, SyncError> + use<> {
        let injected = self.remote.clone();
        let configured = self.inner.configured_remote;
        move |store| {
            if let Some(remote) = injected {
                return Ok(remote);
            }
            if !configured {
                return Err(SyncError::NoRemote);
            }
            Ok(Arc::new(noted_sync::open_remote(store)?))
        }
    }

    /// The HTTP layer of the archiver.
    pub fn fetcher(&self) -> Arc<dyn Fetch> {
        self.fetcher.clone()
    }

    /// Replaces the remote; tests pass an in-process double.
    pub fn with_remote(mut self, remote: Arc<dyn Remote + Send + Sync>) -> AppState {
        self.remote = Some(remote);
        self
    }

    /// Replaces the HTTP layer of the archiver; tests pass canned responses.
    pub fn with_fetcher(mut self, fetcher: Arc<dyn Fetch>) -> AppState {
        self.fetcher = fetcher;
        self
    }
}

pub(crate) fn resolve_bind(bind: &str) -> anyhow::Result<SocketAddr> {
    bind.to_socket_addrs()?
        .next()
        .ok_or_else(|| anyhow::anyhow!("bind address did not resolve"))
}

/// Every route, without state and without the layers of §10.1.
///
/// Page modules own their handlers; they never need to edit this table.
pub fn routes() -> Router<AppState> {
    page_routes(true).merge(api_routes())
}

fn page_routes(has_remote: bool) -> Router<AppState> {
    let pages = Router::new()
        .route("/", get(root))
        .route("/healthz", get(healthz))
        .route("/static/{name}", get(assets::asset))
        .route("/events", get(events::page_events))
        .route("/login", get(login::login_form).post(login::login))
        .route("/logout", post(login::logout))
        .route("/board", get(board::board))
        .route("/items/{id}/advance", post(stages::advance))
        .route("/tree", get(tree::tree))
        .route("/tree/{id}", get(tree::subtree))
        .route("/items", get(items::list).post(item_edit::create))
        .route("/items/new", get(item_edit::new_form))
        .route("/items/{id}/peek", get(items::peek))
        .route("/items/{id}", get(item::show).post(item_edit::update))
        .route("/items/{id}/edit", get(item_edit::edit_form))
        .route(
            "/items/{id}/move",
            get(parent_tree::move_page).post(item::move_item),
        )
        .route(
            "/items/{id}/workflow",
            get(stage_edit::form).post(stage_edit::save),
        )
        .route("/items/{id}/workflow/preview", post(stage_edit::preview))
        .route("/items/{id}/delete", post(item::delete))
        .route(
            "/items/{id}/files",
            post(files::attach_file).layer(axum::extract::DefaultBodyLimit::max(
                (limits::MAX_BLOB_BYTES + limits::MAX_FORM_BYTES) as usize,
            )),
        )
        .route("/items/{id}/resources", post(item::add_resource))
        .route("/items/{id}/resources/{rid}", post(item::edit_resource))
        .route(
            "/items/{id}/resources/{rid}/delete",
            post(item::delete_resource),
        )
        .route(
            "/items/{id}/resources/{rid}/archive",
            post(item::archive_resource),
        )
        .route(
            "/items/{id}/repositories",
            post(repositories::add_repository),
        )
        .route(
            "/items/{id}/repositories/{rid}",
            post(repositories::edit_repository),
        )
        .route("/items/{id}/stages", post(stages::edit_stages))
        .route("/items/{id}/stages/{sid}", post(stages::set_stage))
        .route("/items/{id}/state", post(stages::set_state))
        .route("/board/init", post(board::init))
        .route("/board/columns", post(board::columns))
        .route("/items/{id}/card", post(board::move_card))
        .route("/labels", get(labels::list).post(labels::define))
        .route("/labels/{name}", get(labels::show).post(labels::edit))
        .route("/label-colors.css", get(labels::colors))
        .route("/items/{id}/labels", post(labels::set_labels))
        .route("/items/{id}/stages/{sid}/text", get(stages::text_form))
        .route(
            "/items/{id}/resources/{rid}/note",
            get(item::note_form).post(item::set_note),
        )
        .route("/preview", post(preview::preview))
        .route("/workflows/{slug}/stages", post(workflows::edit_stages))
        .route("/workflows/{slug}/preview", post(workflows::preview))
        .route("/todos", get(todos::list))
        .route("/search", get(search::search))
        .route("/workflows", get(workflows::list))
        .route(
            "/workflows/{slug}",
            get(workflows::show).post(workflows::save),
        )
        .route("/blobs/{sha256}", get(blobs::blob));
    if has_remote {
        pages
            .route("/sync", get(sync::status))
            .route("/sync/run", post(sync::run))
            .route("/sync/conflicts/{id}", post(sync::conflict))
    } else {
        pages
    }
}

fn api_routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/info", get(api::info))
        .route("/api/v1/changes", get(api::changes))
        .route(
            "/api/v1/docs/{*path}",
            get(api::get_doc).put(api::put_doc).delete(api::delete_doc),
        )
        .route(
            "/api/v1/blobs/{sha256}",
            get(api::get_blob).put(api::put_blob),
        )
        .route("/api/v1/events", get(api::events))
}

// Establish the journal watermark before dispatching a page. A later blocking job may
// see a newer snapshot, but never one from before this request arrived.
async fn refresh_dashboard_index(
    State(state): State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if req.extensions().get::<crate::SignedIn>().is_some()
        && let Err(error) = state.index().await
    {
        return crate::pages::layout::PageError::Store(error).into_response();
    }
    next.run(req).await
}

// page_session makes all dashboard responses no-store. Only a generated label
// stylesheet (or the handler's conditional 304) may be cached for revalidation.
async fn label_stylesheet_cache(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    use axum::http::{HeaderValue, Method, StatusCode, header};
    if req.uri().path() != "/label-colors.css" {
        return next.run(req).await;
    }
    let read = matches!(*req.method(), Method::GET | Method::HEAD);
    let mut response = next.run(req).await;
    let css = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/css"));
    let cache = if read
        && (response.status() == StatusCode::NOT_MODIFIED
            || (response.status() == StatusCode::OK && css))
    {
        "no-cache"
    } else {
        "no-store"
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}

/// The complete application: [`routes`] with the state and the layers of §10.1 (Host check,
/// response headers, body limits). Tests drive it with `tower::ServiceExt::oneshot`.
pub fn router(state: AppState) -> Router {
    router_with_api::<api::Bearer>(state, api_routes())
}

fn router_with_api<B: 'static>(state: AppState, api: Router<AppState>) -> Router {
    let pages = page_routes(state.has_remote());
    layered_router::<B>(state, pages, api)
}

fn layered_router<B: 'static>(
    state: AppState,
    pages: Router<AppState>,
    api: Router<AppState>,
) -> Router {
    use axum::middleware::{from_fn, from_fn_with_state};
    state.start_feed();
    pages
        .route_layer(from_fn_with_state(state.clone(), refresh_dashboard_index))
        .merge(
            api.route_layer(from_fn_with_state(state.clone(), api::require_schema))
                .route_layer(from_fn_with_state(
                    state.clone(),
                    crate::auth::authorize_api::<B>,
                )),
        )
        .layer(axum::extract::DefaultBodyLimit::max(
            limits::MAX_FORM_BYTES as usize,
        ))
        .layer(from_fn_with_state(state.clone(), crate::auth::page_session))
        .layer(from_fn_with_state(state.clone(), crate::guard::host_check))
        .layer(from_fn(label_stylesheet_cache))
        .layer(from_fn(crate::guard::security_headers))
        .with_state(state)
}

/// `GET /`: redirects to `/board`.
pub async fn root() -> Redirect {
    Redirect::to("/board")
}

/// `GET /healthz`: 200 and the store's `seq`. Needs no sign-in.
pub async fn healthz(State(state): State<AppState>) -> Response {
    let seq = state.blocking(|s, _| s.head_seq()).await;
    axum::Json(serde_json::json!({"seq": seq})).into_response()
}

// The page-module tests and integration binaries drive the same signed-in browser.
#[cfg(test)]
use crate as server;
#[cfg(test)]
#[path = "../tests/dashboard_forms/mod.rs"]
pub mod dashboard_forms;

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn api_identity_is_independent_of_the_page_session() {
        use super::dashboard_forms::{Browser, text};
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let browser = Browser::with_tokens(vec![crate::config::TokenEntry {
            name: "fixture-device".into(),
            sha256: noted_core::Hash::of(b"fake-device-token").to_string(),
        }])
        .await;
        for cookie in [None, Some(&browser.cookie)] {
            for bearer in [false, true] {
                let mut request = Request::get("/api/v1/info").header("host", "localhost");
                if let Some(cookie) = cookie {
                    request = request.header("cookie", cookie);
                }
                if bearer {
                    request = request.header("authorization", "Bearer fake-device-token");
                }
                let response = browser
                    .app
                    .clone()
                    .oneshot(request.body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                assert_eq!(response.status(), if bearer { 200 } else { 401 });
                assert_eq!(response.headers()["content-type"], "application/json");
                let body: serde_json::Value = serde_json::from_str(&text(response).await).unwrap();
                if bearer {
                    assert_eq!(body["schema"], 1);
                } else {
                    assert_eq!(body["error"]["code"], "unauthorized");
                }
            }
        }
    }

    #[tokio::test]
    async fn index_watermark_tracks_the_scan_across_an_intervening_update() {
        use super::*;
        use noted_core::{Expect, ops};

        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "fixture").unwrap();
        let state = AppState::new(&ServeConfig {
            store: store.clone(),
            bind: "127.0.0.1:0".into(),
            config: Default::default(),
            allow_hosts: vec![],
            open_browser: false,
        })
        .unwrap();
        let (empty, seq) = state.index_at_head().await.unwrap();
        let (id, _) = ops::create_item(
            &store,
            &empty,
            ops::NewItem {
                title: "First".into(),
                ..Default::default()
            },
            "test",
        )
        .unwrap();
        let page = store.changes_since(seq, limits::MAX_CHANGE_PAGE).unwrap();
        let (_, hash) = ops::load_item(&store, &id).unwrap();
        let updated = ops::update_item(
            &store,
            &id,
            ops::ItemPatch {
                title: Some("Second".into()),
                ..Default::default()
            },
            Expect::Hash(hash),
            "test",
        )
        .unwrap();
        {
            // Deliver the page captured before the update, then scan the updated files.
            let mut cache = state.inner.index.lock().unwrap();
            cache.apply_page(&store, page.changes).unwrap();
            assert_eq!(cache.index.get(&id).unwrap().title, "Second");
            assert!(cache.seq < updated.seq);
            assert!(cache.snapshot_at_head(&store).unwrap().is_none());
        }
        let (snapshot, seq) = state.index_at_head().await.unwrap();
        assert_eq!(seq, store.plan_head().unwrap());
        assert_eq!(Some(snapshot.get(&id).unwrap().hash), updated.hash);
        assert!(Arc::ptr_eq(&snapshot, &state.index().await.unwrap()));
        assert!(empty.get(&id).is_none());
        ops::update_item(
            &store,
            &id,
            ops::ItemPatch {
                title: Some("Third".into()),
                ..Default::default()
            },
            Expect::Hash(snapshot.get(&id).unwrap().hash),
            "test",
        )
        .unwrap();
        let (next, next_seq) = state.index_at_head().await.unwrap();
        assert!(next_seq > seq);
        assert_eq!(next.get(&id).unwrap().title, "Third");
        assert_eq!(snapshot.get(&id).unwrap().title, "Second");
    }

    #[test]
    fn index_snapshot_retry_stops_when_the_journal_keeps_advancing() {
        use super::*;
        use noted_core::ops;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "fixture").unwrap();
        let mut cache = CachedIndex {
            seq: store.plan_head().unwrap(),
            index: Arc::new(Index::build(&store).unwrap()),
        };
        for writes in [limits::MAX_PLAN_ATTEMPTS - 1, limits::MAX_PLAN_ATTEMPTS] {
            let mut tries = 0;
            let result = verified_snapshot(|| {
                cache.refresh(&store)?;
                if tries < writes {
                    ops::create_item(
                        &store,
                        &cache.index,
                        ops::NewItem {
                            title: format!("write {tries}"),
                            ..Default::default()
                        },
                        "test",
                    )
                    .unwrap();
                }
                tries += 1;
                cache.snapshot_at_head(&store)
            });
            assert_eq!(tries, limits::MAX_PLAN_ATTEMPTS);
            if writes < tries {
                let (snapshot, seq) = result.unwrap();
                assert!(Arc::ptr_eq(&snapshot, &cache.index));
                assert_eq!(seq, store.plan_head().unwrap());
            } else {
                assert!(
                    matches!(result, Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock)
                );
            }
        }
    }

    #[tokio::test]
    async fn implemented_bearer_route_receives_verified_actor_and_body() {
        use super::*;
        use crate::{auth::BearerAuth as Bearer, config::TokenEntry};
        use axum::{
            body::{Body, to_bytes},
            http::{Request, StatusCode},
        };
        use tower::ServiceExt;
        let dir = tempfile::tempdir().unwrap();
        let cfg = ServeConfig {
            store: Store::init(dir.path(), "fixture").unwrap(),
            bind: "127.0.0.1:0".into(),
            config: ServerConfig {
                tokens: vec![TokenEntry {
                    name: "device".into(),
                    sha256: noted_core::Hash::of(b"fake-token").to_string(),
                }],
                ..ServerConfig::default()
            },
            allow_hosts: vec![],
            open_browser: false,
        };
        let route =
            post(|user: Bearer, body: String| async move { format!("{}:{body}", user.actor) });
        let app = router_with_api::<Bearer>(
            AppState::new(&cfg).unwrap(),
            Router::new().route("/api/v1/test", route),
        );
        let request = || Request::post("/api/v1/test").header("host", "localhost");
        let denied = app
            .clone()
            .oneshot(request().body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
        let response = app
            .oneshot(
                request()
                    .header("authorization", "Bearer fake-token")
                    .body(Body::from("fixture"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            to_bytes(response.into_body(), 100).await.unwrap(),
            "device:fixture"
        );
    }
    #[tokio::test]
    async fn only_successful_label_stylesheets_allow_revalidation() {
        use super::*;
        use axum::{
            body::Body,
            http::{HeaderMap, Request, StatusCode, header},
        };
        use tower::ServiceExt;
        async fn stylesheet(_: crate::SignedIn, headers: HeaderMap) -> Response {
            if headers
                .get(header::IF_NONE_MATCH)
                .is_some_and(|v| v == "\"test\"")
            {
                StatusCode::NOT_MODIFIED.into_response()
            } else if headers.contains_key("x-test-html") {
                axum::response::Html("error page").into_response()
            } else {
                ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], "").into_response()
            }
        }
        let browser = dashboard_forms::Browser::new().await;
        let pages = Router::new()
            .route("/label-colors.css", get(stylesheet))
            .route("/other", get(stylesheet));
        let app = layered_router::<api::Bearer>(browser.state.clone(), pages, api_routes());
        let path = "/label-colors.css";
        let signed = |url: &str| {
            Request::get(url)
                .header("host", "localhost")
                .header("cookie", &browser.cookie)
        };
        for (req, status, cache) in [
            (signed(path), 200, "no-cache"),
            (
                signed(path).header(header::IF_NONE_MATCH, "\"test\""),
                304,
                "no-cache",
            ),
            (signed(path).header("x-test-html", "1"), 200, "no-store"),
            (
                Request::get(path).header("host", "localhost"),
                303,
                "no-store",
            ),
            (
                Request::get(path).header("host", "bad.invalid"),
                403,
                "no-store",
            ),
            (signed("/other"), 200, "no-store"),
        ] {
            let res = app
                .clone()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), status);
            assert_eq!(res.headers()[header::CACHE_CONTROL], cache);
        }
    }

    #[test]
    fn route_table_has_no_conflicts() {
        // axum panics here when two routes overlap or a path is malformed.
        let _ = super::routes();
    }
}
