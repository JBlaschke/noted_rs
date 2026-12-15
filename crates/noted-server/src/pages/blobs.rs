//! Serving archived artefacts: `GET /blobs/{sha256}` with the rules at the end of §8.

// Stub of WP-00: WP-50 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::{self, PageError};

/// `GET /blobs/{sha256}`: the blob with `Content-Security-Policy: sandbox`, `nosniff` and the
/// stored media type; supports `Range`; 404 for a malformed or unknown hash.
pub async fn blob(
    State(state): State<AppState>,
    user: SignedIn,
    Path(sha256): Path<String>,
    headers: HeaderMap,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Blob"))
}
