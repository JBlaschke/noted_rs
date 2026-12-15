//! The sync pages; they exist only when the store has a remote (else 404).

// Stub of WP-00: WP-45 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::extract::{Path, State};
use axum::response::Response;
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::{CsrfForm, NoFields, SignedIn};
use crate::pages::layout::{self, PageError};

/// The form of `POST /sync/conflicts/{id}`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConflictForm {
    /// `restore` or `drop`.
    #[serde(default)]
    pub action: String,
}

/// `GET /sync`: remote, last sync, pending docs, parked conflicts.
pub async fn status(State(state): State<AppState>, user: SignedIn) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Sync"))
}

/// `POST /sync/run`: syncs now on a blocking thread and shows the report.
pub async fn run(
    State(state): State<AppState>,
    user: SignedIn,
    CsrfForm(form): CsrfForm<NoFields>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Sync"))
}

/// `POST /sync/conflicts/{id}`: restores or drops a parked conflict.
pub async fn conflict(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<ConflictForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Sync"))
}
