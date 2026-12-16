// Stub of WP-101a: WP-118a implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{
    AppState,
    auth::{CsrfForm, SignedIn},
    pages::layout::{self, PageError},
};
use axum::{extract::State, response::Response};
use serde::Deserialize;

/// Submitted fields for preview.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PreviewQuery {
    pub item: Option<String>,
}

/// Submitted fields for preview.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PreviewForm {
    pub body: String,
    pub escaped_body: bool,
}

/// Preview page.
pub async fn preview(
    State(state): State<AppState>,
    _user: SignedIn,
    _query: axum::extract::Query<PreviewQuery>,
    _form: CsrfForm<PreviewForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Preview",
        layout::Tab::Tree,
        state.dashboard(),
    ))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn preview_placeholders_use_native_session_and_csrf() {
        crate::app::dashboard_forms::assert_placeholders(&[("POST", "/preview", "Preview")]).await;
    }
}
