//! The shared page frame, the error page and the widgets that several pages use (§10.3).
//!
//! Frame: `.top-bar`, `.desktop-nav`, `.more`, `.tab-bar`, `.page-content`.
//! Components: `.card`, `.badge`, `.btn` (`.secondary`, `.danger`, `.small`), `.filters`,
//! `.values`, `.msgbox`, `.errors`, `.flash`, `.progress`, `.tags`, `.item-ref`, and tables.
//! Enhancement hooks: `data-live` (refreshable region), `data-draft` (protected form),
//! `data-stage-form`, `data-advance-form`, `data-autosubmit`, and `data-tree-node`.
//! Give independent live regions stable, unique names. `data-item` is the item id,
//! `data-stage-row` the stage id; `data-protect-open` and `data-protect-focus` guard
//! an open editor/confirmation or focused move form. The script sets `data-message`
//! on its status region and `data-comparison` on a rejected POST's comparison.
//! Acknowledged stage writes can refresh `data-stages`, `data-stage-row`,
//! `data-item-actions` and `data-subtree-progress` without disturbing open forms.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use maud::{DOCTYPE, Html, html};
use noted_archive::ArchiveError;
use noted_core::ops::OpError;
use noted_core::{Entry, Index, ItemId, Kind, Progress, StageStatus, StoreError, TodoState};
use noted_sync::SyncError;
use std::sync::Arc;

use crate::auth::SignedIn;

/// Dashboard destinations marked by the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// `/board`
    Board,
    /// `/tree`
    Tree,
    /// `/todos`
    Todos,
    /// `/search`
    Search,
    /// `/sync`; shown only when the store has a remote.
    Sync,
    /// `/workflows`
    Workflows,
    /// `/items/new`
    Add,
}

/// The store shown in the frame and the navigation it supports.
#[derive(Debug, Clone, Default)]
pub struct Dashboard {
    /// Display name from the store configuration.
    pub name: Arc<str>,
    /// Include Sync when an upstream is configured.
    pub has_remote: bool,
}

/// What the frame of a page needs.
#[derive(Debug, Clone)]
pub struct Layout<'a> {
    /// The page title, shown in the content heading and in `<title>`.
    pub title: &'a str,
    /// The tab to mark as current.
    pub tab: Option<Tab>,
    /// The signed-in user; `None` on the sign-in page.
    pub user: Option<&'a SignedIn>,
    /// Store identity and available navigation.
    pub store: Dashboard,
}

/// A complete HTML document: the frame of §10.3 around `content`.
pub fn page(layout: &Layout<'_>, content: Html) -> Html {
    document(layout, content, layout.user.is_some())
}

fn document(layout: &Layout<'_>, content: Html, live: bool) -> Html {
    let link = |tab, path: &str, label: &str| {
        html! {
            a href=(path) aria-current=[(layout.tab == Some(tab)).then_some("page")] { (label) }
        }
    };
    let primary = html! {
        (link(Tab::Board, "/board", "Board")) (link(Tab::Todos, "/todos", "Todos"))
        (link(Tab::Tree, "/tree", "Tree")) (link(Tab::Search, "/search", "Search"))
    };
    let more = html! {
        (link(Tab::Workflows, "/workflows", "Workflows"))
        @if layout.store.has_remote { (link(Tab::Sync, "/sync", "Sync")) }
    };
    html! {
        (DOCTYPE) html lang="en" {
            head {
                meta charset="utf-8"; meta name="viewport" content="width=device-width, initial-scale=1";
                title { (layout.title) " · noted" }
                link rel="stylesheet" href="/static/app.css";
                link rel="manifest" href="/static/manifest.webmanifest";
                link rel="icon" href="/static/icon.svg";
                @if live { script defer src="/static/app.js" {} }
            }
            body {
                header.top-bar {
                    div.brand { strong { "noted" } span { (layout.store.name.as_ref()) } }
                    @if let Some(user) = layout.user {
                        @let account = html! {
                            span.account { (&user.actor) }
                            form method="post" action="/logout" { (csrf_field(user)) button.secondary { "Sign out" } }
                        };
                        nav.desktop-nav aria-label="Dashboard" { (primary) (more) }
                        div.desktop-actions {
                            a.btn href="/items/new" aria-current=[(layout.tab == Some(Tab::Add)).then_some("page")] { "New item" }
                            (account)
                        }
                        details.more { summary { "More" } nav aria-label="More" { (more) (account) } }
                    }
                }
                main.page-content.board-width[layout.tab == Some(Tab::Board)] data-live=[live.then_some("page")] {
                    h1 { (layout.title) }
                    (content)
                }
                @if layout.user.is_some() { nav.tab-bar aria-label="Dashboard" {
                    (primary) (link(Tab::Add, "/items/new", "New"))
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

/// The board state of a todo, including explicitly cancelled todos.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoardState {
    /// Every stage is still waiting.
    NotStarted,
    /// Work has begun or a stage is complete.
    InProgress,
    /// A stage is blocked and none is active.
    Blocked,
    /// All stages are complete.
    Done,
    /// Explicitly cancelled; omitted from board columns.
    Cancelled,
}

/// Classifies an entry by the board rule; a note has no state.
pub fn board_state(entry: &Entry) -> Option<BoardState> {
    let todo = entry.todo.as_ref()?;
    Some(match todo.state {
        TodoState::Cancelled => BoardState::Cancelled,
        TodoState::Done => BoardState::Done,
        TodoState::Open if todo.blocked => BoardState::Blocked,
        TodoState::Open if todo.active || entry.progress.done > 0 => BoardState::InProgress,
        TodoState::Open => BoardState::NotStarted,
    })
}

// Keep the words in native selects and column headings identical to their badges.
struct Badge {
    tone: &'static str,
    glyph: &'static str,
    words: &'static str,
}

impl Badge {
    fn stage(status: StageStatus) -> Self {
        let (tone, glyph, words) = match status {
            StageStatus::NotStarted => ("neutral", "○", "Not started"),
            StageStatus::InProgress => ("info", "◐", "In progress"),
            StageStatus::Blocked => ("bad", "⊘", "Blocked"),
            StageStatus::Done => ("ok", "●", "Done"),
            StageStatus::Skipped => ("warn", "⊖", "Skipped"),
        };
        Self { tone, glyph, words }
    }

    fn state(state: BoardState) -> Self {
        match state {
            BoardState::NotStarted => Self::stage(StageStatus::NotStarted),
            BoardState::InProgress => Self::stage(StageStatus::InProgress),
            BoardState::Blocked => Self::stage(StageStatus::Blocked),
            BoardState::Done => Self::stage(StageStatus::Done),
            BoardState::Cancelled => Self {
                tone: "warn",
                glyph: "⊖",
                words: "Cancelled",
            },
        }
    }

    fn render(self) -> Html {
        html! { span class={"badge " (self.tone)} { (self.glyph) " " (self.words) } }
    }
}

/// The human-readable status for a stage selector.
pub fn stage_words(status: StageStatus) -> &'static str {
    Badge::stage(status).words
}

/// The human-readable todo state for a column heading.
pub fn state_words(state: BoardState) -> &'static str {
    Badge::state(state).words
}

/// Renders the glyph and human-readable stage status.
pub fn stage_badge(status: StageStatus) -> Html {
    Badge::stage(status).render()
}

/// Renders a todo's derived board state as a badge.
pub fn state_badge(state: BoardState) -> Html {
    Badge::state(state).render()
}

/// An accessible glyph for a note or a todo.
pub fn kind_glyph(kind: Kind) -> Html {
    let (name, glyph) = match kind {
        Kind::Todo => ("Todo", "☑"),
        Kind::Note => ("Note", "▤"),
    };
    html! { span.kind role="img" aria-label=(name) title=(name) { (glyph) } }
}

/// A linked title with its kind, state and subtree progress.
pub fn item_ref(index: &Index, entry: &Entry) -> Html {
    html! { span.item-ref { (kind_glyph(entry.kind))
        @if let Some(state) = board_state(entry) { (state_badge(state)) }
        a href={"/items/" (entry.id)} { (&entry.title) } (progress(index.rollup(&entry.id)))
    } }
}

/// A path of titles from Tree to the current item.
pub fn breadcrumb(index: &Index, id: &ItemId, title: &str) -> Html {
    html! { nav.breadcrumb aria-label="Breadcrumb" { a href="/tree" { "Tree" }
        @for ancestor in index.ancestors(id).iter().filter_map(|id| index.get(id)) {
            span aria-hidden="true" { "/" } a href={"/items/" (ancestor.id)} { (&ancestor.title) }
        }
        span aria-hidden="true" { "/" } span aria-current="page" { (title) }
    } }
}

/// Pill links to todos filtered by each tag.
pub fn tags(values: &[String]) -> Html {
    html! { @if !values.is_empty() { span.tags { @for tag in values {
        @let query = url::form_urlencoded::Serializer::new(String::new()).append_pair("tag", tag).finish();
        a href={"/todos?" (query)} { (tag) }
    } } } }
}

/// A due date with the word “overdue” when it is before today.
pub fn due_date(due: Option<jiff::civil::Date>, today: jiff::civil::Date) -> Html {
    html! { @if let Some(date) = due { time.due.overdue[date < today] datetime=(date) { (date) @if date < today { " · overdue" } } } }
}

/// A bordered content panel.
pub fn card(content: Html) -> Html {
    html! { section.card { (content) } }
}

/// One pill link for use in a `.filters` navigation group.
pub fn filter_pill(href: &str, label: &str, current: bool) -> Html {
    html! { a href=(href) aria-current=[current.then_some("page")] { (label) } }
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
pub fn not_implemented(what: &str, tab: Tab, store: Dashboard) -> Response {
    let mut response = message_page(StatusCode::NOT_IMPLEMENTED, what, "not implemented");
    response.extensions_mut().insert(PendingPage {
        title: what.to_owned(),
        tab,
        store_name: store.name,
    });
    response
}

// The page-session layer supplies the signed-in frame for a pending page.
#[derive(Clone)]
pub(crate) struct PendingPage {
    title: String,
    tab: Tab,
    store_name: Arc<str>,
}

impl PendingPage {
    pub(crate) fn render(&self, user: &SignedIn, has_remote: bool) -> Response {
        let frame = Layout {
            title: &self.title,
            user: Some(user),
            store: Dashboard {
                name: self.store_name.clone(),
                has_remote,
            },
            tab: Some(self.tab),
        };
        (
            StatusCode::NOT_IMPLEMENTED,
            document(&frame, html! { p { "not implemented" } }, false),
        )
            .into_response()
    }
}

fn message_page(status: StatusCode, title: &str, message: &str) -> Response {
    let layout = Layout {
        title,
        tab: None,
        user: None,
        store: Dashboard::default(),
    };
    (status, page(&layout, html! { p { (message) } })).into_response()
}
