//! The dashboard board (WP-81).
use crate::{AppState, auth::SignedIn, pages::layout};
use axum::extract::State;
use axum::response::Response;

/// Shows the status board.
pub async fn board(State(state): State<AppState>, _: SignedIn) -> Response {
    layout::not_implemented("Board", layout::Tab::Board, state.dashboard())
}
