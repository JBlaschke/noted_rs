// Stub of WP-101a: WP-114 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{
    AppState,
    auth::{CsrfForm, SignedIn},
    pages::layout::{self, PageError},
};
use axum::{extract::State, response::Response};
use serde::Deserialize;

use noted_core::config::StoreConfig;
/// Generates the label colour stylesheet.
pub fn label_css(config: &StoreConfig) -> String {
    todo!()
}

/// Labels page.
pub async fn list(State(state): State<AppState>, _user: SignedIn) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Labels",
        layout::Tab::Labels,
        state.dashboard(),
    ))
}

/// Submitted fields for define label.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct LabelForm {
    pub hash: String,
    pub name: String,
    pub color: String,
    pub description: String,
}

/// Define label page.
pub async fn define(
    State(state): State<AppState>,
    _user: SignedIn,
    _form: CsrfForm<LabelForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Define label",
        layout::Tab::Labels,
        state.dashboard(),
    ))
}

/// Label page.
pub async fn show(
    State(state): State<AppState>,
    _user: SignedIn,
    _path: axum::extract::Path<String>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Label",
        layout::Tab::Labels,
        state.dashboard(),
    ))
}

/// Submitted fields for edit label.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct LabelEditForm {
    pub hash: String,
    pub action: String,
    pub name: String,
    pub color: String,
    pub description: String,
}

/// Edit label page.
pub async fn edit(
    State(state): State<AppState>,
    _user: SignedIn,
    _path: axum::extract::Path<String>,
    _form: CsrfForm<LabelEditForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Edit label",
        layout::Tab::Labels,
        state.dashboard(),
    ))
}

/// Label colors page.
pub async fn colors(
    State(state): State<AppState>,
    _user: SignedIn,
    _headers: axum::http::HeaderMap,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Label colors",
        layout::Tab::Labels,
        state.dashboard(),
    ))
}

/// Submitted fields for set labels.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct LabelsForm {
    pub hash: String,
    pub add: Vec<String>,
    pub remove: Vec<String>,
    pub next: String,
}

/// Set labels page.
pub async fn set_labels(
    State(state): State<AppState>,
    _user: SignedIn,
    _path: axum::extract::Path<String>,
    _form: CsrfForm<LabelsForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Set labels",
        layout::Tab::Labels,
        state.dashboard(),
    ))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn labels_placeholders_use_native_session_and_csrf() {
        crate::app::dashboard_forms::assert_placeholders(&[
            ("GET", "/labels", "Labels"),
            ("GET", "/labels/slurm", "Label"),
            ("GET", "/label-colors.css", "Label colors"),
            ("POST", "/labels", "Define label"),
            ("POST", "/labels/slurm", "Edit label"),
            ("POST", "/items/id/labels", "Set labels"),
        ])
        .await;
    }
}
