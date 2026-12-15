//! The todo list and the routes that change stages and the state of a todo.

// Stub of WP-00: WP-33 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use noted_core::{Hash, Progress, StageStatus, TodoState};
use serde::{Deserialize, Serialize};

use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::layout::{self, PageError};

/// The query of `GET /todos`. Unknown values fall back to the defaults.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct TodosQuery {
    /// `active`, `blocked`, `open` (default), `done`, `cancelled` or `all`.
    #[serde(default)]
    pub view: Option<String>,
    /// Only todos with this tag.
    #[serde(default)]
    pub tag: Option<String>,
    /// Only todos made from this workflow.
    #[serde(default)]
    pub workflow: Option<String>,
    /// Only todos whose title contains this text.
    #[serde(default)]
    pub q: Option<String>,
    /// `due` (default), `updated` or `tree`.
    #[serde(default)]
    pub sort: Option<String>,
}

/// The form of `POST /items/{id}/stages/{sid}`. `app.js` sends the same fields with `fetch`.
#[derive(Debug, Clone, Deserialize)]
pub struct StageForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// The new status, for example `done`.
    pub status: String,
}

/// The JSON answer of `POST /items/{id}/stages/{sid}` to a request with
/// `Accept: application/json`; a form post is answered with a redirect to the item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageAnswer {
    /// The new hash of the item: the `hash` field of the next request.
    pub hash: Hash,
    /// The stage id.
    pub stage: String,
    /// The status of the stage now.
    pub status: StageStatus,
    /// The state of the todo now.
    pub state: TodoState,
    /// The progress of the todo now.
    pub progress: Progress,
}

/// The form of `POST /items/{id}/stages`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StagesForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// `add`, `rename`, `note`, `up`, `down` or `remove`.
    #[serde(default)]
    pub action: String,
    /// The stage id; not used by `add`.
    #[serde(default)]
    pub stage: String,
    /// The name for `add` and `rename`, the note for `note`.
    #[serde(default)]
    pub text: String,
}

/// The form of `POST /items/{id}/state`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StateForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// `cancel` or `reopen`.
    #[serde(default)]
    pub action: String,
}

/// `GET /todos?view=&tag=&workflow=&q=&sort=`: the todo list with progress bars.
pub async fn list(
    State(state): State<AppState>,
    user: SignedIn,
    Query(query): Query<TodosQuery>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Todos"))
}

/// `POST /items/{id}/stages/{sid}`: sets a stage status. Answers [`StageAnswer`] as JSON to
/// `Accept: application/json`, else a redirect.
pub async fn set_stage(
    State(state): State<AppState>,
    user: SignedIn,
    Path((id, sid)): Path<(String, String)>,
    headers: HeaderMap,
    CsrfForm(form): CsrfForm<StageForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Set stage"))
}

/// `POST /items/{id}/stages`: adds, renames, reorders or removes a stage.
pub async fn edit_stages(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<StagesForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Edit stages"))
}

/// `POST /items/{id}/state`: cancels or reopens a todo.
pub async fn set_state(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<StateForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Set state"))
}
