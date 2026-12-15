//! The shared state of all handlers and the router with every route of §7.1 and §10.2.

// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::response::{Redirect, Response};
use axum::routing::{get, post};
use noted_archive::Fetch;
use noted_core::{Index, Store};
use noted_sync::{Remote, SyncError};

use crate::config::ServerConfig;
use crate::pages::{blobs, item, login, search, sync, todos, tree, workflows};
use crate::{ServeConfig, api, assets, events};

/// The state every handler gets. Cheap to clone.
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    config: ServerConfig,
}

impl AppState {
    /// Checks the configuration (D18: a non-loopback bind needs users), builds the index and
    /// loads the sessions. Starts no task and binds nothing, so router tests can use it.
    pub fn new(cfg: &ServeConfig) -> anyhow::Result<AppState> {
        todo!()
    }

    /// The store. Call it only inside [`AppState::blocking`].
    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    /// The server configuration.
    pub fn config(&self) -> &ServerConfig {
        &self.inner.config
    }

    /// The index at the newest change the server has seen.
    pub fn index(&self) -> Arc<Index> {
        todo!()
    }

    /// Runs `f` with the store and the current index on a blocking thread (D19).
    pub async fn blocking<T, F>(&self, f: F) -> T
    where
        F: FnOnce(&Store, &Index) -> T + Send + 'static,
        T: Send + 'static,
    {
        todo!()
    }

    /// Whether the served store has a remote; decides whether the Sync pages exist.
    pub fn has_remote(&self) -> bool {
        todo!()
    }

    /// The remote of the served store, for the Sync page.
    pub fn remote(&self) -> Result<Arc<dyn Remote + Send + Sync>, SyncError> {
        todo!()
    }

    /// The HTTP layer of the archiver.
    pub fn fetcher(&self) -> Arc<dyn Fetch> {
        todo!()
    }

    /// Replaces the remote; tests pass an in-process double.
    pub fn with_remote(self, remote: Arc<dyn Remote + Send + Sync>) -> AppState {
        todo!()
    }

    /// Replaces the HTTP layer of the archiver; tests pass canned responses.
    pub fn with_fetcher(self, fetcher: Arc<dyn Fetch>) -> AppState {
        todo!()
    }
}

/// Every route, without state and without the layers of §10.1.
///
/// Page modules own their handlers; they never need to edit this table.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(root))
        .route("/healthz", get(healthz))
        .route("/static/{name}", get(assets::asset))
        .route("/events", get(events::page_events))
        .route("/login", get(login::login_form).post(login::login))
        .route("/logout", post(login::logout))
        .route("/tree", get(tree::tree))
        .route("/tree/{id}", get(tree::subtree))
        .route("/items", post(item::create))
        .route("/items/new", get(item::new_form))
        .route("/items/{id}", get(item::show).post(item::update))
        .route("/items/{id}/edit", get(item::edit_form))
        .route("/items/{id}/move", post(item::move_item))
        .route("/items/{id}/delete", post(item::delete))
        .route("/items/{id}/resources", post(item::add_resource))
        .route(
            "/items/{id}/resources/{rid}/archive",
            post(item::archive_resource),
        )
        .route("/items/{id}/stages", post(todos::edit_stages))
        .route("/items/{id}/stages/{sid}", post(todos::set_stage))
        .route("/items/{id}/state", post(todos::set_state))
        .route("/todos", get(todos::list))
        .route("/search", get(search::search))
        .route("/workflows", get(workflows::list))
        .route(
            "/workflows/{slug}",
            get(workflows::show).post(workflows::save),
        )
        .route("/sync", get(sync::status))
        .route("/sync/run", post(sync::run))
        .route("/sync/conflicts/{id}", post(sync::conflict))
        .route("/blobs/{sha256}", get(blobs::blob))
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

/// The complete application: [`routes`] with the state and the layers of §10.1 (Host check,
/// response headers, body limits). Tests drive it with `tower::ServiceExt::oneshot`.
pub fn router(state: AppState) -> Router {
    // WP-30 adds the layers here.
    routes().with_state(state)
}

/// `GET /`: redirects to `/tree`.
pub async fn root() -> Redirect {
    Redirect::to("/tree")
}

/// `GET /healthz`: 200 and the store's `seq`. Needs no sign-in.
pub async fn healthz(State(state): State<AppState>) -> Response {
    todo!()
}

#[cfg(test)]
mod tests {
    #[test]
    fn route_table_has_no_conflicts() {
        // axum panics here when two routes overlap or a path is malformed.
        let _ = super::routes();
    }
}
