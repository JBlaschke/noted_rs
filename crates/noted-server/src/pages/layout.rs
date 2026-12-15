//! The shared page frame, the error page and the widgets that several pages use (§10.3).
//!
//! The class names that `app.css` and `app.js` rely on are listed here by WP-30.

// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use maud::{DOCTYPE, Html, html};
use noted_archive::ArchiveError;
use noted_core::ops::OpError;
use noted_core::{Progress, StoreError};
use noted_sync::SyncError;

use crate::auth::SignedIn;

/// The entries of the tab bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// `/tree`
    Tree,
    /// `/todos`
    Todos,
    /// `/search`
    Search,
    /// `/sync`; shown only when the store has a remote.
    Sync,
    /// `/workflows`; shown in the place of Sync when the store has no remote.
    Workflows,
    /// `/items/new`
    Add,
}

/// What the frame of a page needs.
#[derive(Debug, Clone, Copy)]
pub struct Layout<'a> {
    /// The page title, shown in the top bar and in `<title>`.
    pub title: &'a str,
    /// The tab to mark as current.
    pub tab: Option<Tab>,
    /// The signed-in user; `None` on the sign-in page.
    pub user: Option<&'a SignedIn>,
    /// Whether the store has a remote (decides Sync or Workflows in the tab bar).
    pub has_remote: bool,
}

/// A complete HTML document: the frame of §10.3 around `content`.
pub fn page(layout: &Layout<'_>, content: Html) -> Html {
    todo!()
}

/// The hidden `csrf` field that every form of a signed-in page carries.
pub fn csrf_field(user: &SignedIn) -> Html {
    todo!()
}

/// A `<progress>` element with the text `done/total` beside it; nothing for an empty
/// progress.
pub fn progress(progress: Progress) -> Html {
    todo!()
}

/// Why a page handler could not answer; becomes an error page in the shared frame. Stale
/// saves (409) and validation errors (422) are not errors of this kind: the handler renders
/// the form again.
#[derive(Debug, thiserror::Error)]
pub enum PageError {
    /// 404: no such item, workflow, blob or conflict.
    #[error("not found")]
    NotFound,
    /// 400: a request the page's own forms and links never send.
    #[error("{0}")]
    BadRequest(String),
    /// An op failed for another reason than a stale or invalid input.
    #[error(transparent)]
    Op(#[from] OpError),
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A sync call failed.
    #[error(transparent)]
    Sync(#[from] SyncError),
    /// An archive failed.
    #[error(transparent)]
    Archive(#[from] ArchiveError),
}

impl IntoResponse for PageError {
    fn into_response(self) -> Response {
        todo!()
    }
}

/// The answer of a handler that no work package has implemented yet: status 501.
pub fn not_implemented(what: &str) -> Response {
    let body = html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { "noted" }
            }
            body {
                main {
                    h1 { (what) }
                    p { "not implemented" }
                }
            }
        }
    };
    (StatusCode::NOT_IMPLEMENTED, body).into_response()
}
