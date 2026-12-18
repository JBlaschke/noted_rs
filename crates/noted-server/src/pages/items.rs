// Stub of WP-131: WP-138 implements this file; both handlers are v1.1 adapters.
//! The Items page and its preview pane: `GET /items` and `GET /items/{id}/peek` (§10.2).

use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::PageError;

/// `GET /items`. The raw query string is read by `ItemFilter::from_query`, which drops an
/// unknown key, value or label and fills a repeated `label`; `open` (the item in the preview
/// pane) is read from the same string.
// v1.1 adapter: WP-138 replaces this body. It redirects to `/tree`, except that a search
// text goes to the search page, which answers it until then.
pub async fn list(
    State(_state): State<AppState>,
    _user: SignedIn,
    RawQuery(query): RawQuery,
) -> Result<Response, PageError> {
    let text = query.as_deref().and_then(|raw| {
        url::form_urlencoded::parse(raw.as_bytes())
            .find(|(key, value)| key == "q" && !value.trim().is_empty())
            .map(|(_, value)| value.trim().to_owned())
    });
    let Some(text) = text else {
        return Ok(Redirect::to("/tree").into_response());
    };
    let q: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
    Ok(Redirect::to(&format!("/search?q={q}")).into_response())
}

/// `GET /items/{id}/peek`: the preview pane's fragment. A fragment needs a session (401, not
/// the login redirect of a page) and a same-origin request (403).
// v1.1 adapter: WP-138 replaces the 404 body and keeps the two checks.
pub async fn peek(
    State(state): State<AppState>,
    user: Result<SignedIn, Response>,
    headers: HeaderMap,
    Path(_id): Path<String>,
) -> Result<Response, PageError> {
    if let Err(rejection) = user {
        let denied = if rejection.status() == StatusCode::SEE_OTHER {
            StatusCode::UNAUTHORIZED.into_response()
        } else {
            rejection
        };
        return Ok(denied);
    }
    if !crate::guard::request_same_site(&state, &headers) {
        return Ok(StatusCode::FORBIDDEN.into_response());
    }
    Err(PageError::NotFound)
}
