//! The stage page `GET` and `POST /items/{id}/workflow` and its preview (§10.2 "Stage page", D47).

use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::layout::PageError;
use axum::extract::{Path, State};
use axum::response::Response;
use serde::Deserialize;

/// The fields of the stage page's form.
#[derive(Deserialize)]
pub struct StageForm {
    hash: Option<String>,
}

/// The stage page of a todo.
pub async fn form(
    State(_state): State<AppState>,
    _user: SignedIn,
    Path(_id): Path<String>,
) -> Result<Response, PageError> {
    Err(PageError::NotFound)
}

/// Saves the stage list of a todo in one write.
pub async fn save(
    State(_state): State<AppState>,
    _user: SignedIn,
    Path(_id): Path<String>,
    CsrfForm(_form): CsrfForm<StageForm>,
) -> Result<Response, PageError> {
    Err(PageError::NotFound)
}

/// Draws the graph and the effects of a draft without saving it.
pub async fn preview(
    State(_state): State<AppState>,
    _user: SignedIn,
    Path(_id): Path<String>,
    CsrfForm(_form): CsrfForm<StageForm>,
) -> Result<Response, PageError> {
    Err(PageError::NotFound)
}
