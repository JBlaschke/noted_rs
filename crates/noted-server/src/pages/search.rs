//! The old search address, which redirects to the Items page (D40).

use axum::extract::{Query, State};
use axum::response::Response;
use noted_core::{ItemFilter, ItemSort};
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::PageError;

/// The query of `GET /search`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SearchQuery {
    /// The text to search for; absent or empty gives the list without a text.
    #[serde(default)]
    pub q: Option<String>,
}

/// `GET /search?q=Q` redirects to `/items?q=Q&sort=best`.
pub async fn search(
    State(_): State<AppState>,
    _user: SignedIn,
    Query(query): Query<SearchQuery>,
) -> Result<Response, PageError> {
    let filter = ItemFilter {
        text: query.q.filter(|q| !q.trim().is_empty()),
        sort: ItemSort::Best,
        ..ItemFilter::default()
    };
    Ok(super::tree::found(&format!("/items?{}", filter.to_query())))
}
