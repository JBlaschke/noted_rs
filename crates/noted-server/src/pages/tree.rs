//! The old tree addresses, which redirect to the Items page (D40).
use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::PageError;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

/// A 302 to `location`.
pub(super) fn found(location: &str) -> Response {
    match header::HeaderValue::from_str(location) {
        Ok(value) => (StatusCode::FOUND, [(header::LOCATION, value)]).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// `GET /tree` redirects to `/items`.
pub async fn tree(State(_): State<AppState>, _user: SignedIn) -> Result<Response, PageError> {
    Ok(found("/items"))
}

/// `GET /tree/{id}` redirects to `/items?root={id}`, the id as it was written.
pub async fn subtree(
    State(_): State<AppState>,
    _user: SignedIn,
    Path(id): Path<String>,
) -> Result<Response, PageError> {
    let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
    Ok(found(&format!("/items?root={id}")))
}
