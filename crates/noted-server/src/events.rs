//! Server-Sent Events fed by `Store::subscribe`: `GET /events` for the pages and the stream
//! behind `GET /api/v1/events`.

// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::extract::State;
use axum::response::Response;

use crate::app::AppState;
use crate::auth::SignedIn;

/// `GET /events`: `hello {seq}`, then `changed {seq, paths}` for every change.
pub async fn page_events(State(state): State<AppState>, user: SignedIn) -> Response {
    todo!()
}

/// An SSE response: `hello {seq}`, then `changed` for every change (with `paths` when
/// `with_paths`), a keep-alive comment every 15 s; ends at shutdown.
pub fn stream(state: &AppState, with_paths: bool) -> Response {
    todo!()
}
