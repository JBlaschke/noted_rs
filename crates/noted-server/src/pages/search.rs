//! The search page: `GET /search?q=`.

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use maud::html;
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::{Layout, PageError, Tab, item_ref, page};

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
    let query = query.q.unwrap_or_default();
    let index = if query.trim().is_empty() {
        None
    } else {
        Some((
            state.index().await?,
            state
                .blocking(|s, _| noted_core::ops::load_config(s))
                .await?
                .0
                .labels,
        ))
    };

    let layout = Layout {
        editor: false,
        title: "Search",
        tab: Some(Tab::Search),
        user: Some(&user),
        store: state.dashboard(),
    };
    let content = html! {
        form.card.search-form method="get" action="/search" role="search" {
            label for="search-query" { "Search items"
                input type="search" id="search-query" name="q" value=(&query);
            }
            button.btn type="submit" { "Search" }
        }
        @if let Some((index, definitions)) = index {
            @let results = index.search(&query, usize::MAX);
            @if results.is_empty() {
                p.msgbox { "No matching items" }
            } @else {
                ol.card.search-hits role="list" {
                    @for (entry, snippet) in results.into_iter().filter_map(|hit| Some((index.get(&hit.id)?, hit.snippet))) {
                        li {
                            (item_ref(&index, entry))
                            (super::layout::labels(&entry.tags, &definitions))
                            @if let Some(snippet) = snippet { p.page-muted { (snippet) } }
                        }
                    }
                }
            }
        }
    };
    Ok(page(&layout, content).into_response())
}
