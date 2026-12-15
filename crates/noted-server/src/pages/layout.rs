//! The shared page frame, the error page and the widgets that several pages use (§10.3).
//!
//! The frame has `.top-bar`, `.page-content`, `.tab-bar` and `.progress`.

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
    let fourth = if layout.has_remote {
        (Tab::Sync, "/sync", "Sync")
    } else {
        (Tab::Workflows, "/workflows", "Workflows")
    };
    html! {
        (DOCTYPE) html lang="en" {
            head {
                meta charset="utf-8"; meta name="viewport" content="width=device-width, initial-scale=1";
                title { (layout.title) " · noted" }
                link rel="stylesheet" href="/static/app.css";
                link rel="manifest" href="/static/manifest.webmanifest";
                link rel="icon" href="/static/icon.svg";
                @if layout.user.is_some() { script defer src="/static/app.js" {} }
            }
            body {
                header.top-bar { h1 { (layout.title) }
                    @if let Some(user) = layout.user { form method="post" action="/logout" { (csrf_field(user)) button type="submit" { "Sign out" } } }
                }
                main.page-content { (content) }
                @if layout.user.is_some() { nav.tab-bar aria-label="Dashboard" {
                    @for (tab, path, label) in [(Tab::Tree, "/tree", "Tree"), (Tab::Todos, "/todos", "Todos"), (Tab::Search, "/search", "Search"), fourth, (Tab::Add, "/items/new", "Add")] {
                        a href=(path) aria-current=[(layout.tab == Some(tab)).then_some("page")] { (label) }
                    }
                } }
            }
        }
    }
}

/// The hidden `csrf` field that every form of a signed-in page carries.
pub fn csrf_field(user: &SignedIn) -> Html {
    html! { input type="hidden" name="csrf" value=(&user.csrf); }
}

/// A `<progress>` element with the text `done/total` beside it; nothing for an empty
/// progress.
pub fn progress(progress: Progress) -> Html {
    html! { @if progress.total != 0 { span.progress { progress value=(progress.done) max=(progress.total) {} " " (progress.done) "/" (progress.total) } } }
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
        let (status, message) = match self {
            Self::NotFound => (StatusCode::NOT_FOUND, "not found"),
            Self::BadRequest(ref message) => (StatusCode::BAD_REQUEST, message.as_str()),
            _ => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not complete the request",
            ),
        };
        message_page(status, "Error", message)
    }
}

/// The answer of a handler that no work package has implemented yet: status 501.
pub fn not_implemented(what: &str) -> Response {
    let mut response = message_page(StatusCode::NOT_IMPLEMENTED, what, "not implemented");
    response
        .extensions_mut()
        .insert(PendingPage(what.to_owned()));
    response
}

// Stub handlers have no layout arguments. The page-session layer supplies the
// normal signed-in frame until each page begins rendering its own content.
#[derive(Clone)]
pub(crate) struct PendingPage(String);

impl PendingPage {
    pub(crate) fn render(&self, user: &SignedIn, has_remote: bool) -> Response {
        let frame = Layout {
            title: &self.0,
            user: Some(user),
            has_remote,
            tab: None,
        };
        (
            StatusCode::NOT_IMPLEMENTED,
            page(&frame, html! { p { "not implemented" } }),
        )
            .into_response()
    }
}

fn message_page(status: StatusCode, title: &str, message: &str) -> Response {
    let layout = Layout {
        title,
        tab: None,
        user: None,
        has_remote: false,
    };
    (status, page(&layout, html! { p { (message) } })).into_response()
}
