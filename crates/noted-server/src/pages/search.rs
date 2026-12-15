//! The search page: `GET /search?q=`.

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use maud::html;
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::{Layout, PageError, Tab, page};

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
    let empty = query.trim().is_empty();
    let results = if empty {
        Vec::new()
    } else {
        let query = query.clone();
        state
            .blocking(move |_, index| {
                index
                    .search(&query, usize::MAX)
                    .into_iter()
                    .filter_map(|hit| {
                        let entry = index.get(&hit.id)?;
                        Some((hit, entry.title.clone()))
                    })
                    .collect()
            })
            .await
    };

    let layout = Layout {
        title: "Search",
        tab: Some(Tab::Search),
        user: Some(&user),
        has_remote: state.has_remote(),
    };
    let content = html! {
        form method="get" action="/search" role="search" {
            label for="search-query" { "Search items" }
            div { input type="search" id="search-query" name="q" value=(query); }
            button type="submit" { "Search" }
        }
        @if !empty {
            @if results.is_empty() {
                p { "No matching items" }
            } @else {
                ol {
                    @for (hit, title) in results {
                        li {
                            a href=(format!("/items/{}", hit.id)) { (title) }
                            @if let Some(snippet) = hit.snippet {
                                p { (snippet) }
                            }
                        }
                    }
                }
            }
        }
    };
    Ok(page(&layout, content).into_response())
}
