//! The shared page frame, the error page and the widgets that several pages use (§10.3).
//!
//! Frame: `.top-bar`, `.desktop-nav`, `.desktop-actions` (the search and user pop-overs), `.more`,
//! `.tab-bar`, `.page-content`.
//! Components: `.card`, `.badge`, `.btn` (`.secondary`, `.quiet`, `.danger`, `.small`),
//! `.button-row`, `.filters`, `.values`, `.msgbox`, `.errors`, `.flash`, `.progress`, `.tags`,
//! `.item-ref`, and tables (`.rows`).
//! Common parts (v1.3): `data-pop` (a pop-over), `data-pick`, `data-pick-search`,
//! `data-pick-list` and `data-pick-count` (the picker), `data-toast` and `data-side`.
//! Enhancement hooks: `data-live` (refreshable region), `data-draft` (protected form),
//! `data-stage-form`, `data-advance-form`, `data-autosubmit`, and `data-tree-node`.
//! Give independent live regions stable, unique names. `data-item` is the item id,
//! `data-stage-row` the stage id; `data-protect-open` and `data-protect-focus` guard
//! an open editor/confirmation or focused move form. The script sets `data-message`
//! on its status region and `data-comparison` on a rejected POST's comparison.
//! Acknowledged stage writes can refresh `data-stages`, `data-stage-row`,
//! `data-item-body`, `data-child-items`, `data-linked-items`, `data-resource-list`,
//! `data-state-form`, `data-item-heading`, `data-item-values`, `data-activity-count`, `data-activity-list`,
//! `data-item-actions` and `data-subtree-progress` without disturbing open forms.
//! Board: `data-board`, `data-column`, `data-card`, `data-hash`, `data-card-form`,
//! `data-closed` and `data-move-message` identify lists, versions, posts and Undo.
//! Stages: `data-stage-summary`, `data-stage-controls` and `data-tracker` distinguish
//! replaceable summaries and graphs from controls that may hold drafts.
//! Editors: `data-editor`, `data-preview` and `data-editor-preview` identify a textarea,
//! its preview URL and output. `data-cancel` is the form's destination on quit;
//! `data-unsaved` protects a form returned with uncommitted input.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use maud::{DOCTYPE, Html, html};
use noted_archive::ArchiveError;
use noted_core::label::LabelDef;
use noted_core::ops::OpError;
use noted_core::{Entry, Index, ItemId, Kind, Progress, StageStatus, StoreError};
use noted_sync::SyncError;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::auth::SignedIn;

/// Dashboard destinations marked by the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// `/board`
    Board,
    /// `/items`, and the pages that `/tree`, `/todos` and `/search` still draw.
    Items,
    /// `/workflows`
    Workflows,
    /// `/labels`
    Labels,
    /// `/sync`; shown only when the store has a remote.
    Sync,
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
    /// Whether this page has an editor field.
    pub editor: bool,
}

/// A complete HTML document: the frame of §10.3 around `content`.
pub fn page(layout: &Layout<'_>, content: Html) -> Html {
    document(layout, content, layout.user.is_some(), true)
}

/// The item header contains its own heading below the breadcrumb.
pub(super) fn item_page(layout: &Layout<'_>, content: Html) -> Html {
    document(layout, content, true, false)
}

fn document(layout: &Layout<'_>, content: Html, live: bool, heading: bool) -> Html {
    let link = |tab, path: &str, label: &str| {
        html! {
            a href=(path) aria-current=[(layout.tab == Some(tab)).then_some("page")] { (label) }
        }
    };
    let primary = html! {
        (link(Tab::Board, "/board", "Board")) (link(Tab::Items, "/items", "Items"))
    };
    let more = html! {
        (link(Tab::Workflows, "/workflows", "Workflows"))
        (link(Tab::Labels, "/labels", "Labels"))
        @if layout.store.has_remote { (link(Tab::Sync, "/sync", "Sync")) }
    };
    html! {
        (DOCTYPE) html lang="en" {
            head {
                meta charset="utf-8"; meta name="viewport" content="width=device-width, initial-scale=1";
                title { (layout.title) " · noted" }
                link rel="stylesheet" href="/static/app.css";
                link rel="stylesheet" href="/label-colors.css";
                link rel="manifest" href="/static/manifest.webmanifest";
                link rel="icon" href="/static/icon.svg";
                @if live { script defer src="/static/app.js" {} }
                @if layout.editor { script defer src="/static/editor-glue.js" {} }
            }
            body {
                header.top-bar {
                    div.brand { strong { "noted" } span { (layout.store.name.as_ref()) } }
                    @if let Some(user) = layout.user {
                        @let logout = html! {
                            form method="post" action="/logout" { (csrf_field(user)) button.secondary { "Sign out" } }
                        };
                        @let search = html! {
                            form method="get" action="/items" role="search" {
                                input type="search" name="q" aria-label="Search items" placeholder="Search items" autocomplete="off";
                                button.secondary { "Search" }
                            }
                        };
                        nav.desktop-nav aria-label="Dashboard" { (primary) (more) }
                        div.desktop-actions {
                            div.header-search {
                                (pop(html! { span aria-hidden="true" { "⌕" } span.sr-only { "Search items" } }, search, false))
                            }
                            a.btn href="/items/new" aria-current=[(layout.tab == Some(Tab::Add)).then_some("page")] { "New item" }
                            div.user-pop {
                                (pop(html! { span.sr-only { "Account " } span.account { (&user.actor) } span aria-hidden="true" { " ▾" } }, logout.clone(), false))
                            }
                        }
                        details.more { summary { "More" } nav aria-label="More" {
                            (more) span.account { (&user.actor) } (logout)
                        } }
                    }
                }
                main.page-content data-live=[live.then_some("page")] {
                    @if heading { h1 { (layout.title) } }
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

/// Normalizes browser text to LF.
pub fn lf(body: &str) -> String {
    body.replace("\r\n", "\n").replace('\r', "\n")
}
/// Escapes NULs and literal backslashes for a form field.
pub fn escape_nuls(body: &str) -> String {
    body.replace('\\', r"\\").replace('\0', r"\0")
}
/// Reads a form field using its submitted escape mode.
pub fn submitted_text(text: &str, escaped: bool) -> Result<String, String> {
    let body = lf(text);
    if !escaped {
        return Ok(body);
    }
    let mut decoded = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        decoded.push(if ch == '\\' {
            match chars.next() {
                Some('0') => '\0',
                Some('\\') => '\\',
                _ => return Err(r"use \0 for NUL and \\ for a backslash".into()),
            }
        } else {
            ch
        });
    }
    Ok(decoded)
}

/// Hidden session and observed item version fields.
pub fn version_fields(user: &SignedIn, hash: noted_core::Hash) -> Html {
    html! { (csrf_field(user)) (version_field(&hash.to_string(), None)) }
}

// Chromium identifies forms on Back by their action and leading restorable control names.
// A hidden input is not restorable; put a hidden text control before any editable controls.
pub(super) fn version_field(version: &str, external_controls_owner: Option<&str>) -> Html {
    html! {
        input hidden readonly type="text" name={"revision-" (version)} value="";
        @if let Some(owner) = external_controls_owner {
            // Chromium restores controls with an explicit form= separately from their owner.
            // Restore the hash with them: if its old option is gone, submit no usable version.
            select hidden name="hash" form=(owner) {
                option value="" {} option value=(version) selected {}
            }
        } @else {
            input type="hidden" name="hash" value=(version);
        }
    }
}

/// A `<progress>` element with the text `done/total` beside it; nothing for an empty
/// progress.
pub fn progress(progress: Progress) -> Html {
    html! { @if progress.total != 0 { span.progress { progress value=(progress.done) max=(progress.total) {} " " (progress.done) "/" (progress.total) } } }
}

pub use noted_core::{WorkState, work_state};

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

    fn state(state: WorkState) -> Self {
        match state {
            WorkState::NotStarted => Self::stage(StageStatus::NotStarted),
            WorkState::InProgress => Self::stage(StageStatus::InProgress),
            WorkState::Blocked => Self::stage(StageStatus::Blocked),
            WorkState::Done => Self::stage(StageStatus::Done),
            WorkState::Cancelled => Self {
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
pub fn state_words(state: WorkState) -> &'static str {
    Badge::state(state).words
}

/// Renders the glyph and human-readable stage status.
pub fn stage_badge(status: StageStatus) -> Html {
    Badge::stage(status).render()
}

/// Renders a todo's derived board state as a badge.
pub fn state_badge(state: WorkState) -> Html {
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
        @if let Some(state) = work_state(entry) { (state_badge(state)) }
        a href={"/items/" (entry.id)} { (&entry.title) } (progress(index.rollup(&entry.id)))
    } }
}

/// A path of titles from Items to the current item.
pub fn breadcrumb(index: &Index, id: &ItemId, title: &str) -> Html {
    html! { nav.breadcrumb aria-label="Breadcrumb" { a href="/items" { "Items" }
        @for ancestor in index.ancestors(id).iter().filter_map(|id| index.get(id)) {
            " " span aria-hidden="true" { "/" } " " a href={"/items/" (ancestor.id)} { (&ancestor.title) }
        }
        " " span aria-hidden="true" { "/" } " " span aria-current="page" { (title) }
    } }
}

/// Pill links to each label's dashboard page.
pub fn labels(values: &[String], defs: &BTreeMap<String, LabelDef>) -> Html {
    html! { @if !values.is_empty() { span.tags { @for name in values {
        (linked_label(name, defs.get(name)))
    } } } }
}

pub(super) fn linked_label(name: &str, def: Option<&LabelDef>) -> Html {
    let segment: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
    label_pill(
        name,
        def,
        Some(&format!("/labels/{}", segment.replace('+', "%20"))),
    )
}

/// Today's civil date in the server's time zone.
pub fn today() -> jiff::civil::Date {
    noted_core::todo::local_date(jiff::Timestamp::now())
}

/// A local timestamp with the exact instant in its tooltip and machine-readable value.
pub fn timestamp(at: jiff::Timestamp) -> Html {
    let local = jiff::tz::TimeZone::system().to_datetime(at);
    html! { time datetime=(at) title=(at) { (local.strftime("%-d %b %Y, %H:%M")) } }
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
            editor: false,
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
            document(&frame, html! { p { "not implemented" } }, false, true),
        )
            .into_response()
    }
}

fn message_page(status: StatusCode, title: &str, message: &str) -> Response {
    let layout = Layout {
        editor: false,
        title,
        tab: None,
        user: None,
        store: Dashboard::default(),
    };
    (status, page(&layout, html! { p { (message) } })).into_response()
}

/// A pill for an item label.
pub fn label_pill(name: &str, def: Option<&LabelDef>, href: Option<&str>) -> maud::Html {
    let class = if def.and_then(|label| label.color).is_some() {
        format!("label l-{name}")
    } else {
        "label".into()
    };
    html! { @if let Some(href) = href { a class=(class) href=(href) { (name) } }
    @else { span class=(class) { (name) } } }
}
/// Description of a Markdown editor field.
pub struct EditorField<'a> {
    pub name: &'a str,
    pub value: &'a str,
    pub label: &'a str,
    pub preview: bool,
    pub item: Option<&'a ItemId>,
    pub rows: u32,
}
/// Renders an editor field: the label (the header of the text pane) with its textarea and, with
/// a preview, a pane of its own with the header "Preview" around the empty preview region. The
/// pane and the region are `hidden` until a script shows them, and the header shows only from
/// 900 px; under it the script's "Write" and "Read" tabs choose between the two panes.
pub fn editor_field(field: &EditorField<'_>) -> maud::Html {
    let preview = field.preview.then(|| {
        field
            .item
            .map_or_else(|| "/preview".into(), |id| format!("/preview?item={id}"))
    });
    html! { div.editor-field {
        label { span.editor-head { (field.label) } textarea name=(field.name) rows=(field.rows) data-editor data-preview=[preview] {
            "\n" (field.value)
        } }
        @if field.preview {
            div.editor-preview hidden {
                p.editor-head hidden { "Preview" }
                div.markdown data-editor-preview hidden {}
            }
        }
    } }
}
/// Wraps sections in the item sidebar.
pub fn sidebar(sections: maud::Html) -> maud::Html {
    html! { aside.attributes.card data-side { (sections) } }
}

/// A pop-over: a `<details>` whose summary is the value in compact form and whose panel opens
/// under it. `open` draws the panel open, for a form that was refused. A panel that holds a
/// form is `data-protect-open`, so a live refresh leaves it alone.
///
/// The helper takes no other hook. A page that needs one (`data-column-menu`) puts it on a
/// wrapper around the pop-over: `ui.js` finds a pop-over by its own hook and never by its
/// parent, so a wrapper changes nothing. In the side column of the desktop layout the open panel
/// is part of its row, not a floating box. A Cancel link in the panel (`a[data-cancel]`): with
/// the panel's own form it follows its link, unless another form of the page holds typed text,
/// and then it only puts back the panel's own controls; inside a larger form it puts back only
/// what the pop-over changed and never resets the form. Esc and a click outside only close:
/// ticks and typed text stay.
pub fn pop(summary: Html, panel: Html, open: bool) -> Html {
    let protect = panel.clone().into_string().contains("<form");
    html! {
        details.pop data-pop data-protect-open[protect] open[open] {
            summary { (summary) }
            div.pop-panel { (panel) }
        }
    }
}

/// One option of a [`picker`]: the value it posts, the text it shows and whether it is ticked.
pub struct PickOption<'a> {
    /// The value posted under the field's name.
    pub value: &'a str,
    /// The text of the option's `<label>`.
    pub label: Html,
    /// Whether the box is ticked.
    pub picked: bool,
}

/// How a [`picker`] hands its choice to the server.
pub enum PickKind<'a> {
    /// The picker is the field of its own form (the item page's Labels, the Board's filters):
    /// the boxes are named `field`, which the handler reads as a `Vec`; `was` is the set the
    /// page showed ticked, one hidden `was` each; `new_field` names a "New label" text field
    /// and must not be the name of any other field of the form.
    Own {
        /// The values that were ticked when the page was drawn.
        was: &'a [&'a str],
        /// The name of the "New label" text field, if the picker has one.
        new_field: Option<&'a str>,
    },
    /// The picker sits inside a larger form (the editor): its boxes have no name, so nothing
    /// of it is posted, and the block is `hidden` until a script shows it. The script writes the
    /// choice into the form's own field named `field` (a text field of comma-separated values or
    /// a `<select>`), which stays the only thing posted; without a script the form shows that
    /// field alone.
    Into,
}

/// A searchable list of checkboxes (radios when `multi` is false) for the panel of a [`pop`],
/// or for a larger form (see [`PickKind`]). Without a script an `Own` list is a scrolling box
/// of plain boxes (only the search field, which does nothing then, is hidden); Save and Cancel
/// are the caller's [`button_row`].
///
/// A search typed into the list is no draft: it posts nothing and live refresh goes on. An
/// `Into` picker reads the form's field when its pop-over opens, splitting at a comma or any
/// white space as the server does, and a tick or an untick then adds or removes that one word;
/// the other words stay as they were typed.
pub fn picker(field: &str, options: &[PickOption<'_>], multi: bool, kind: PickKind<'_>) -> Html {
    let box_type = if multi { "checkbox" } else { "radio" };
    let (name, was, new_field) = match kind {
        PickKind::Own { was, new_field } => (Some(field), was, new_field),
        PickKind::Into => (None, &[][..], None),
    };
    html! {
        div.pick data-pick=(field) hidden[name.is_none()] {
            input.pick-search type="search" data-pick-search hidden autocomplete="off"
                aria-label={"Search " (field)} placeholder="Search";
            div.pick-list data-pick-list role="group" aria-label=(field) {
                @for option in options {
                    label.pick-option {
                        input type=(box_type) name=[name] value=(option.value) checked[option.picked];
                        span { (option.label) }
                    }
                }
            }
            p.pick-count data-pick-count aria-live="polite" { (options.len()) " of " (options.len()) }
            @if let Some(new_field) = new_field {
                label.pick-new { "New label" input type="text" name=(new_field) autocomplete="off"; }
            }
            @for value in was { input type="hidden" name="was" value=(value); }
        }
    }
}

/// The toast: one fixed box per page, present from the load and empty when there is nothing to
/// say. `undo` is the Undo form, if any. A script fills the box, times it and closes it.
///
/// A page script may replace all children of the box with a new message: `ui.js` puts the close
/// button back. A hook of the page (`data-move-message`) goes on a wrapper around the box.
pub fn toast(text: Html, undo: Option<Html>) -> Html {
    html! {
        div.toast data-toast role="status" aria-live="polite" {
            @if undo.is_some() || !text.clone().into_string().is_empty() {
                span.toast-text { (text) }
                @if let Some(undo) = undo { (undo) }
            }
        }
    }
}

/// A row of the side column: the label, the value and, where it can be edited, the pencil
/// (the caller's pop-over or link, with its accessible name). On the desktop layout the pencil's
/// open panel is drawn in the flow under the row and the edit cell spans the row while it is open.
pub fn side_row(label: &str, value: Html, edit: Option<Html>) -> Html {
    html! {
        div.side-row {
            span.side-label { (label) }
            div.side-value { (value) }
            @if let Some(edit) = edit { div.side-edit { (edit) } }
        }
    }
}

/// Buttons that belong together, side by side, in the order given: the caller puts the primary
/// first.
pub fn button_row(buttons: Vec<Html>) -> Html {
    html! { div.button-row { @for button in &buttons { (button) } } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pending_label_page_uses_the_signed_in_frame_without_an_editor() {
        let store = Dashboard {
            name: "Fixture store".into(),
            has_remote: false,
        };
        let response = not_implemented("Labels", Tab::Labels, store);
        let pending = response.extensions().get::<PendingPage>().unwrap();
        let user = SignedIn {
            actor: "fixture".into(),
            csrf: "fake-fixture-token".into(),
        };
        let page = pending.render(&user, false);
        assert_eq!(page.status(), StatusCode::NOT_IMPLEMENTED);
        let bytes = axum::body::to_bytes(page.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = std::str::from_utf8(&bytes).unwrap();
        assert!(html.contains("Fixture store"));
        assert!(html.contains("/logout"));
        assert!(!html.contains("/static/editor-glue.js"));
    }
}
