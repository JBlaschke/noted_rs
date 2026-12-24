//! The parent tree and the wider view `GET /items/{id}/move` (§10.2 "Parent tree", M11, D46).

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::{self, PageError};
use axum::extract::{Path, State};
use axum::response::Response;

/// The wider view of the parent tree (the first commit declares it; the next fills it in).
pub async fn move_page(
    State(state): State<AppState>,
    _user: SignedIn,
    Path(_raw): Path<String>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Move",
        layout::Tab::Items,
        state.dashboard(),
    ))
}
