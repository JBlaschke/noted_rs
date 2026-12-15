//! The dashboard board (WP-81).
use crate::{auth::SignedIn, pages::layout};
use axum::response::Response;

/// Shows the status board.
pub async fn board(
    axum::extract::State(state): axum::extract::State<crate::AppState>,
    _: SignedIn,
) -> Response {
    layout::not_implemented("Board", layout::Tab::Board, state.dashboard())
}
