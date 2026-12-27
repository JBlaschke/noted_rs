//! `POST /items/{id}/repositories` and `POST /items/{id}/repositories/{rid}` (M12, D48, D53).

use axum::extract::{Path, State};
use axum::response::Response;
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::layout::PageError;

/// The form of both routes.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RepositoryForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// The address, with an optional `#BRANCH`.
    #[serde(default)]
    pub address: String,
    /// The branch or tag, or empty.
    #[serde(default)]
    pub branch: String,
    /// The title, or empty.
    #[serde(default)]
    pub title: String,
    /// The Markdown note, or empty.
    #[serde(default)]
    pub note: String,
}

/// `POST /items/{id}/repositories`: adds a repository.
pub async fn add_repository(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    CsrfForm(form): CsrfForm<RepositoryForm>,
) -> Result<Response, PageError> {
    let _ = (state, user, raw, form);
    Err(PageError::NotFound)
}

/// `POST /items/{id}/repositories/{rid}`: edits a repository.
pub async fn edit_repository(
    State(state): State<AppState>,
    user: SignedIn,
    Path((raw, rid)): Path<(String, String)>,
    CsrfForm(form): CsrfForm<RepositoryForm>,
) -> Result<Response, PageError> {
    let _ = (state, user, raw, rid, form);
    Err(PageError::NotFound)
}
