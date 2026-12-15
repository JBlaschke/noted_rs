//! The tree browser: `GET /tree` and `GET /tree/{id}`.

// Stub of WP-00: WP-32 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::extract::{Path, State};
use axum::response::Response;

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::{self, PageError};

/// `GET /tree`: the whole tree.
pub async fn tree(State(state): State<AppState>, user: SignedIn) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Tree"))
}

/// `GET /tree/{id}`: the subtree of one item.
pub async fn subtree(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Tree"))
}
