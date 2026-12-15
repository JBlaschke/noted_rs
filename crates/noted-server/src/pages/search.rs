//! The search page: `GET /search?q=`.

// Stub of WP-00: WP-35 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::extract::{Query, State};
use axum::response::Response;
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::{self, PageError};

/// The query of `GET /search`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SearchQuery {
    /// The text to search for; absent or empty shows only the search field.
    #[serde(default)]
    pub q: Option<String>,
}

/// `GET /search?q=`: the search field and the hits.
pub async fn search(
    State(state): State<AppState>,
    user: SignedIn,
    Query(query): Query<SearchQuery>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Search"))
}
