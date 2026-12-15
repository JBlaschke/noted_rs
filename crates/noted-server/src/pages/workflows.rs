//! The workflow pages: list, show and edit stage templates (D8).

// Stub of WP-00: WP-33 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::extract::{Path, State};
use axum::response::Response;
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::layout::{self, PageError};

/// The form of `POST /workflows/{slug}`: one `stage_name` and one `stage_description` per
/// row; rows with an empty name are ignored.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WorkflowForm {
    /// The hash of the workflow file the form was made from; empty for a new workflow.
    #[serde(default)]
    pub hash: Option<String>,
    /// The name shown to users.
    #[serde(default)]
    pub name: String,
    /// The description, or empty.
    #[serde(default)]
    pub description: String,
    /// The stage names, in order.
    #[serde(default)]
    pub stage_name: Vec<String>,
    /// The stage descriptions, parallel to `stage_name`.
    #[serde(default)]
    pub stage_description: Vec<String>,
}

/// `GET /workflows`: the workflows of the store.
pub async fn list(State(state): State<AppState>, user: SignedIn) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Workflows"))
}

/// `GET /workflows/{slug}`: the editor of one workflow; an unknown slug shows an empty editor
/// for a new workflow.
pub async fn show(
    State(state): State<AppState>,
    user: SignedIn,
    Path(slug): Path<String>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Workflow"))
}

/// `POST /workflows/{slug}`: creates or replaces a workflow.
pub async fn save(
    State(state): State<AppState>,
    user: SignedIn,
    Path(slug): Path<String>,
    CsrfForm(form): CsrfForm<WorkflowForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Workflow"))
}
