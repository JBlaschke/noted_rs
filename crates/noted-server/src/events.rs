//! Server-Sent Events fed by `Store::subscribe`: `GET /events` for the pages and the stream
//! behind `GET /api/v1/events`.

use axum::response::{
    IntoResponse, Sse,
    sse::{Event, KeepAlive},
};
use futures_util::{StreamExt, stream};
use serde_json::json;
use std::convert::Infallible;
use tokio::sync::broadcast::error::RecvError;

use axum::extract::State;
use axum::response::Response;

use crate::app::AppState;
use crate::auth::SignedIn;

/// `GET /events`: `hello {seq}`, then `changed {seq, paths}` for every change.
pub async fn page_events(
    State(state): State<AppState>,
    _: SignedIn,
    headers: axum::http::HeaderMap,
) -> Response {
    if state.config().users.is_empty() {
        return stream(&state, true);
    }
    let Some(raw) = crate::auth::session_cookie(&headers) else {
        return axum::http::StatusCode::UNAUTHORIZED.into_response();
    };
    let hash = noted_core::Hash::of(raw.as_bytes()).to_string();
    let browser = state.clone();
    stream_until(&state, true, async move {
        browser.auth().session_ended(hash).await
    })
}

/// An SSE response: `hello {seq}`, then `changed` for every change (with `paths` when
/// `with_paths`), a keep-alive comment every 15 s; ends at shutdown.
pub fn stream(state: &AppState, with_paths: bool) -> Response {
    stream_until(state, with_paths, std::future::pending())
}

fn stream_until(
    state: &AppState,
    with_paths: bool,
    ended: impl Future<Output = ()> + Send + 'static,
) -> Response {
    let (seq, rx) = state.changes();
    let hello = Event::default()
        .event("hello")
        .data(json!({"seq": seq}).to_string());
    let stop = state.streams_end();
    let updates = stream::unfold((rx, state.clone()), move |(mut rx, state)| async move {
        let data = match rx.recv().await {
            Ok(c) if with_paths => json!({"seq": c.seq, "paths": [c.path]}),
            Ok(c) => json!({"seq": c.seq}),
            // A slow consumer must refresh its entire view if paths were missed.
            Err(RecvError::Lagged(_)) => {
                let (seq, fresh) = state.changes();
                rx = fresh;
                if with_paths {
                    json!({"seq": seq, "paths": []})
                } else {
                    json!({"seq": seq})
                }
            }
            Err(RecvError::Closed) => return None,
        };
        Some((
            Ok::<_, Infallible>(Event::default().event("changed").data(data.to_string())),
            (rx, state),
        ))
    });
    let events = stream::once(async move { Ok(hello) })
        .chain(updates)
        .take_until(ended)
        .take_until(stop.cancelled_owned());
    Sse::new(events)
        .keep_alive(KeepAlive::new().interval(noted_core::limits::SSE_KEEP_ALIVE))
        .into_response()
}
