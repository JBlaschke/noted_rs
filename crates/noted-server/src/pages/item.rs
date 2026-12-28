//! The item pages: show, create, edit, move, delete (WP-32) and the resource routes (WP-52).
//!
//! Every form that changes an item carries the item's `hash`. The fields of the form structs
//! below belong to the work package that implements the handler.

use crate::pages::{
    activity, files,
    layout::{escape_nuls, lf},
    repositories, stages,
};
use crate::render::{MarkdownPage, RenderCtx};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect};
use maud::{Html, html};
use noted_core::{
    Expect, Hash, Index, Item, ItemId, Store,
    item::ResourceKind,
    ops::{self, DeleteMode, OpError, Placement},
};

use axum::extract::{Path, Query, State};
use axum::response::Response;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::item_edit::{WorkflowOptions, due_form, field_text};
use crate::pages::layout::{self, PageError};
use crate::pages::parent_tree::{ParentTree, Place, can_move, parent_tree};

/// The form of `POST /items/{id}/move`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MoveForm {
    /// The sibling named when the reorder control was rendered.
    #[serde(default)]
    pub neighbour: String,
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// `up` or `down` (reorder among the siblings), or `to` (move under `parent`).
    #[serde(default)]
    pub action: String,
    /// With `to`: the id of the new parent; empty = make it a root item.
    #[serde(default)]
    pub parent: String,
}

/// The form of `POST /items/{id}/delete`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DeleteForm {
    /// Version of the target.
    #[serde(default)]
    pub hash: Option<String>,
    /// Digest of the affected identities and versions.
    #[serde(default)]
    pub versions: String,
    /// `subtree` or `reparent`.
    #[serde(default)]
    pub mode: String,
}

/// The form of `POST /items/{id}/resources`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ResourceForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// The URL of the link.
    #[serde(default)]
    pub url: String,
    /// The title, or empty.
    #[serde(default)]
    pub title: String,
    /// Present (any value) when the link is to be archived at once.
    #[serde(default)]
    pub archive: Option<String>,
}

/// The form of `POST /items/{id}/resources/{rid}/archive`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ArchiveForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
}

/// `POST /items/{id}/resources`: adds a link (WP-52).
pub async fn add_resource(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    CsrfForm(form): CsrfForm<ResourceForm>,
) -> Result<Response, PageError> {
    resource_post(state, user, id(&raw)?, ResourceAction::Add(form)).await
}

/// `POST /items/{id}/resources/{rid}/archive`: archives a link on a blocking thread (WP-52).
pub async fn archive_resource(
    State(state): State<AppState>,
    user: SignedIn,
    Path((raw, rid)): Path<(String, String)>,
    CsrfForm(form): CsrfForm<ArchiveForm>,
) -> Result<Response, PageError> {
    resource_post(state, user, id(&raw)?, ResourceAction::Archive(rid, form)).await
}

/// The form of `POST /items/{id}/resources/{rid}` (an edit pop-over of the Resources panel).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ResourceEditForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// The address of a link; absent for a file.
    #[serde(default)]
    pub url: Option<String>,
    /// The title; empty removes it. Absent leaves it as it is.
    #[serde(default)]
    pub title: Option<String>,
}

/// The form of `POST /items/{id}/resources/{rid}/delete`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ResourceDeleteForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
}

/// `POST /items/{id}/resources/{rid}`: edits a link's address and a resource's title (WP-135b).
pub async fn edit_resource(
    State(state): State<AppState>,
    user: SignedIn,
    Path((raw, rid)): Path<(String, String)>,
    CsrfForm(form): CsrfForm<ResourceEditForm>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |store, index| {
            let post = ResourcePost {
                store,
                index,
                user: &user,
                dashboard,
                id,
                rid: &rid,
                hash: form.hash.clone(),
                typed: Typed::ResourceEdit {
                    resource: rid.clone(),
                    url: form.url.clone(),
                    title: form.title.clone(),
                },
                stale: "The item changed since the page was loaded. Look at the current values and save again.",
                done: format!("/items/{id}#resource-{rid}"),
            };
            let patch = ops::ResourcePatch {
                // A browser strips the blanks around a `type=url` value; so does this.
                url: form.url.as_deref().map(|url| url.trim().to_owned()),
                title: form.title.map(Some),
            };
            post.run(|expect| {
                ops::edit_resource(store, &id, &rid, patch, Expect::Hash(expect), &user.actor)
            })
        })
        .await
}

/// `POST /items/{id}/resources/{rid}/delete`: removes a resource (WP-135b).
pub async fn delete_resource(
    State(state): State<AppState>,
    user: SignedIn,
    Path((raw, rid)): Path<(String, String)>,
    CsrfForm(form): CsrfForm<ResourceDeleteForm>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |store, index| {
            let post = ResourcePost {
                store,
                index,
                user: &user,
                dashboard,
                id,
                rid: &rid,
                hash: form.hash,
                typed: Typed::ResourceDelete {
                    resource: rid.clone(),
                },
                stale: "The item changed; look again and delete.",
                done: format!("/items/{id}#resources"),
            };
            post.run(|expect| {
                ops::remove_resource(store, &id, &rid, Expect::Hash(expect), &user.actor)
            })
        })
        .await
}

/// What the Edit and Delete handlers share: the write, and the page drawn again when it is refused.
struct ResourcePost<'a> {
    store: &'a Store,
    index: &'a Index,
    user: &'a SignedIn,
    dashboard: layout::Dashboard,
    id: ItemId,
    rid: &'a str,
    /// The `hash` as posted.
    hash: Option<String>,
    /// The posted values, shown again in the pop-over that was refused.
    typed: Typed,
    /// The reason of a 409.
    stale: &'static str,
    /// Where a write goes to.
    done: String,
}

impl ResourcePost<'_> {
    /// Checks the posted version, then runs `write` with it; a refusal draws the page again.
    fn run<T>(self, write: impl FnOnce(Hash) -> Result<T, OpError>) -> Result<Response, PageError> {
        let (item, current) = load(self.store, self.id)?;
        let expect = match expected(&self.hash, current) {
            Ok(expect) => expect,
            Err(issue) => return self.refuse(issue),
        };
        if item.resource(self.rid).is_none() {
            return Err(PageError::NotFound);
        }
        match write(expect) {
            Ok(_) => Ok(Redirect::to(&self.done).into_response()),
            Err(e) => {
                let issue = Issue::op(e)?;
                self.refuse(issue)
            }
        }
    }

    fn refuse(self, issue: Issue) -> Result<Response, PageError> {
        let draft = Draft {
            status: issue.0,
            reason: if issue.0 == StatusCode::CONFLICT {
                self.stale.to_owned()
            } else {
                issue.1
            },
            hash: self.hash,
            typed: self.typed,
        };
        item_response(
            self.store,
            self.index,
            self.user,
            self.dashboard,
            self.id,
            &ShowQuery::default(),
            draft.status,
            Some(&draft),
        )
    }
}

enum ResourceAction {
    Add(ResourceForm),
    Archive(String, ArchiveForm),
}

impl ResourceAction {
    fn archive_slot(
        &self,
    ) -> Result<Option<tokio::sync::SemaphorePermit<'static>>, tokio::sync::TryAcquireError> {
        static SLOTS: tokio::sync::Semaphore =
            tokio::sync::Semaphore::const_new(noted_core::limits::ARCHIVE_MAX_CONCURRENT);
        match self {
            Self::Add(f) if f.archive.is_none() => Ok(None),
            _ => SLOTS.try_acquire().map(Some),
        }
    }

    fn submitted(&self) -> Html {
        match self {
            Self::Add(form) => {
                html! { fieldset { legend { "Submitted link" } (resource_inputs(form)) } }
            }
            Self::Archive(rid, _) => html! { p { "Archive resource: " (rid) } },
        }
    }
}

async fn resource_post(
    state: AppState,
    user: SignedIn,
    id: ItemId,
    action: ResourceAction,
) -> Result<Response, PageError> {
    let Ok(permit) = action.archive_slot() else {
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            "archive workers are busy; try again later",
        )
            .into_response());
    };
    let host = state.config().archive.clone();
    let fetcher = state.fetcher();
    let dashboard = state.dashboard();
    state.blocking(move |store, index| {
        let _permit = permit;
        let raw_hash = match &action {
            ResourceAction::Add(f) => &f.hash,
            ResourceAction::Archive(_, f) => &f.hash,
        };
        let missing = |added: bool| {
            if !raw_hash.as_deref().is_some_and(|h| h.parse::<Hash>().is_ok()) {
                return Err(PageError::NotFound);
            }
            Ok(page(false, layout::Tab::Items, "Deleted item", &user, dashboard.clone(), StatusCode::CONFLICT, html! {
                p role="alert" {
                    @if added { "Link added before deletion. " }
                    "This item no longer exists or cannot be read. Copy the submitted data below to recover it."
                }
                (action.submitted())
                input type="hidden" name="hash" value=[raw_hash.as_deref()];
            }))
        };
        let (item, current) = match load(store, id) {
            Err(e) if unavailable(&e) => return missing(false),
            result => result?,
        };
        let mut added = false;
        let mut apply = || -> Result<(), PageError> {
            let (rid, url, hash) = match &action {
                ResourceAction::Add(f) => {
                    let new = ops::NewResource {
                        url: f.url.clone(),
                        title: (!f.title.is_empty()).then(|| f.title.clone()),
                        note: None,
                    };
                    let (rid, change) = ops::add_resource(
                        store, &id, new, Expect::Hash(current), &user.actor,
                    )?;
                    added = true;
                    if f.archive.is_none() {
                        return Ok(());
                    }
                    let url = noted_core::item::address_as_pasted(&f.url);
                    (rid, url, change.hash.ok_or(PageError::NotFound)?)
                }
                ResourceAction::Archive(rid, _) => {
                    let r = item.resource(rid)
                        .ok_or_else(|| PageError::BadRequest("unknown resource".into()))?;
                    if r.kind() == ResourceKind::Repository {
                        return Err(PageError::BadRequest("a repository has no archived copy".into()));
                    }
                    (rid.clone(), r.url.clone(), current)
                }
            };
            let mut options = noted_archive::ArchiveOptions::from_config(&store.config()?.archive, host.allow_private);
            options.max_bytes = options.max_bytes.min(host.max_bytes.unwrap_or(noted_core::limits::ARCHIVE_MAX_BYTES));
            if !host.allow_private {
                options.command.clear();
            }
            let archived = noted_archive::archive_url_with(store, &url, &options, fetcher.as_ref())?;
            ops::set_archive(
                store, &id, &rid, &archived.blob, archived.title.as_deref(),
                Expect::Hash(hash), &user.actor,
            )?;
            Ok(())
        };
        let issue = match expected(raw_hash, current) {
            Err(issue) => issue,
            Ok(_) => match apply() {
                Ok(()) => return Ok(redirect(id)),
                Err(PageError::Op(e)) => Issue::op(e)?,
                Err(PageError::Archive(e)) => Issue::invalid(e),
                Err(PageError::BadRequest(e)) => Issue::invalid(e),
                Err(e) => return Err(e),
            }
        };
        let (item, hash) = match load(store, id) {
            Err(e) if unavailable(&e) => return missing(added),
            result => result?,
        };
        let submitted = match &action {
            ResourceAction::Add(f) if !added => resource_form(&user, id, hash, Some(f)),
            _ => action.submitted(),
        };
        Ok(page(false, layout::Tab::Items, &item.title, &user, dashboard, issue.0, html!{
            p role="alert" { @if added {"link added; "} (issue.1) }
            h2 {"Submitted"} (submitted)
            h2 {"Current"} (detail(store, index, &item, hash, &user, None, None)?)
        }))
    }).await
}

fn resource_form(user: &SignedIn, id: ItemId, hash: Hash, draft: Option<&ResourceForm>) -> Html {
    html! {
        form data-unsaved[draft.is_some()] method="post" action={"/items/" (id) "/resources"} {
            (layout::version_fields(user, hash))
            (resource_inputs(draft.unwrap_or(&ResourceForm::default())))
            (layout::button_row(vec![html! { button { "Add link" } }, cancel_link(id, "Cancel")]))
        }
    }
}

fn resource_inputs(form: &ResourceForm) -> Html {
    html! {
        label { "URL" input name="url" type="url" value=(&form.url) required; }
        label { "Title" input name="title" value=(&form.title); }
        label { input type="checkbox" name="archive" checked[form.archive.is_some()]; "Archive now" }
    }
}

pub(super) fn id(raw: &str) -> Result<ItemId, PageError> {
    raw.parse().map_err(|_| PageError::NotFound)
}
pub(super) fn load(store: &Store, id: ItemId) -> Result<(Item, Hash), PageError> {
    ops::load_item(store, &id).map_err(|e| match e {
        OpError::NotFound(_) => PageError::NotFound,
        e => e.into(),
    })
}
pub(super) fn redirect(id: ItemId) -> Response {
    Redirect::to(&format!("/items/{id}")).into_response()
}

pub(super) fn unavailable(error: &PageError) -> bool {
    matches!(
        error,
        PageError::NotFound
            | PageError::Op(
                OpError::Unreadable { .. }
                    | OpError::Invalid(_)
                    | OpError::Store(noted_core::StoreError::TooLarge { .. })
            )
    )
}
pub(super) fn page(
    editor: bool,
    tab: layout::Tab,
    title: &str,
    user: &SignedIn,
    dashboard: layout::Dashboard,
    status: StatusCode,
    content: Html,
) -> Response {
    (
        status,
        layout::page(
            &layout::Layout {
                editor,
                title,
                user: Some(user),
                store: dashboard,
                tab: Some(tab),
            },
            content,
        ),
    )
        .into_response()
}
pub(super) struct Issue(pub(super) StatusCode, pub(super) String);
impl Issue {
    pub(super) fn invalid(msg: impl ToString) -> Self {
        Self(StatusCode::UNPROCESSABLE_ENTITY, msg.to_string())
    }
    pub(super) fn stale() -> Self {
        Self(
            StatusCode::CONFLICT,
            "This item or its tree changed since the page was loaded".into(),
        )
    }
    pub(super) fn op(e: OpError) -> Result<Self, PageError> {
        if e.is_stale() {
            Ok(Self::stale())
        } else if matches!(
            e,
            OpError::Store(
                noted_core::StoreError::TooLarge { .. } | noted_core::StoreError::Invalid { .. }
            )
        ) {
            Ok(Self::invalid(e))
        } else if matches!(e, OpError::Store(_)) {
            Err(e.into())
        } else {
            Ok(Self::invalid(e))
        }
    }
}
pub(super) fn expected(raw: &Option<String>, current: Hash) -> Result<Hash, Issue> {
    let submitted = raw
        .as_deref()
        .unwrap_or("")
        .parse()
        .map_err(|_| Issue::invalid("invalid item version"))?;
    if submitted == current {
        Ok(submitted)
    } else {
        Err(Issue::stale())
    }
}
pub(super) fn parent(raw: &str) -> Result<Option<ItemId>, Issue> {
    if raw.is_empty() {
        Ok(None)
    } else {
        raw.parse()
            .map(Some)
            .map_err(|_| Issue::invalid("invalid parent id"))
    }
}
fn links(index: &Index, ids: &[ItemId]) -> Html {
    let today = layout::today();
    html! { ul {
        @for entry in ids.iter().filter_map(|id| index.get(id)) {
            li { (layout::item_ref(index, entry)) " " (layout::due_date(entry.todo.as_ref().and_then(|t| t.due), today)) }
        }
    } }
}

// Follow stored parents (including damaged ones), as delete_item does. Stable
// order and fixed-width ids/hashes give the confirmation an unambiguous digest.
fn affected(index: &Index, id: ItemId, mode: DeleteMode) -> Vec<ItemId> {
    use std::collections::{BTreeSet, HashMap};
    let mut kids = HashMap::<_, Vec<_>>::new();
    for e in index.entries() {
        kids.entry(e.parent).or_default().push(e.id);
    }
    let mut seen = BTreeSet::new();
    let mut stack = vec![id];
    while let Some(node) = stack.pop() {
        if seen.insert(node)
            && (mode == DeleteMode::Subtree || node == id)
            && let Some(children) = kids.get(&Some(node))
        {
            stack.extend(children)
        }
    }
    seen.into_iter().collect()
}
fn digest(index: &Index, ids: &[ItemId]) -> Hash {
    let mut h = noted_core::Hasher::new();
    for e in ids.iter().filter_map(|id| index.get(id)) {
        h.update(e.id.to_string().as_bytes());
        h.update(e.hash.as_bytes());
    }
    h.finish()
}
fn peers(index: &Index, item: &Item) -> [Option<ItemId>; 2] {
    let siblings = item
        .parent
        .map_or_else(|| index.roots(), |p| index.children(&p));
    let Some(at) = siblings.iter().position(|id| *id == item.id) else {
        return [None, None];
    };
    [
        at.checked_sub(1).and_then(|i| siblings.get(i)).copied(),
        siblings.get(at + 1).copied(),
    ]
}
/// The values typed into a refused row form of the side column.
pub(super) enum Typed {
    /// The submitted `action` of the State form.
    State(String),
    /// The `label`, `was` and `new` fields of the Labels form.
    Labels {
        label: Vec<String>,
        was: Vec<String>,
        new: String,
    },
    /// The submitted `due` of the Due form.
    Due(String),
    /// The submitted `parent` of the Parent form.
    Parent(String),
    /// The `url` and `title` posted by the Edit form of the resource `resource` (`None`: not sent).
    ResourceEdit {
        resource: String,
        url: Option<String>,
        title: Option<String>,
    },
    /// The Delete form of the resource `resource`.
    ResourceDelete { resource: String },
    /// The `title` typed into the Attach file form (`None`: not sent); the file is not kept.
    Attach { title: Option<String> },
    /// The form of the Add repository pop-over (`resource` is `None`) or of the Edit pop-over of
    /// the repository `resource`.
    Repository {
        resource: Option<String>,
        form: super::repositories::RepositoryForm,
    },
}

/// A refused row form (409 or 422): the page is drawn again with its panel open.
pub(super) struct Draft {
    pub(super) status: StatusCode,
    pub(super) reason: String,
    /// The `hash` the form was posted with.
    pub(super) hash: Option<String>,
    pub(super) typed: Typed,
}

impl Draft {
    /// The version the redrawn form carries: the current one after a 409, so that Save applies
    /// the typed values to what the page now shows, and the posted one after a 422.
    pub(super) fn version(&self, current: Hash) -> String {
        match self.hash.as_deref().filter(|h| h.parse::<Hash>().is_ok()) {
            Some(posted) if self.status != StatusCode::CONFLICT => posted.to_owned(),
            _ => current.to_string(),
        }
    }
    pub(super) fn alert(&self) -> Html {
        html! { p.errors role="alert" { (&self.reason) } }
    }
}

fn parent_title<'a>(index: &'a Index, raw: &str) -> &'a str {
    if raw.is_empty() {
        return "Root";
    }
    raw.parse()
        .ok()
        .and_then(|id| index.get(&id))
        .map_or("Unavailable item", |entry| entry.title.as_str())
}
fn pencil(what: &str) -> Html {
    html! { span aria-hidden="true" { "✎" } span.sr-only { (what) } }
}

/// Cancel of a pop-over in a resource card: the item page again. The empty query keeps the href
/// from being the exact `/items/ID` of the links that the notes in the list make (`tests/render.rs`).
pub(super) fn card_cancel(id: ItemId) -> Html {
    html! { a.btn.secondary data-cancel href={"/items/" (id) "?"} { "Cancel" } }
}

fn cancel_link(id: ItemId, text: &str) -> Html {
    html! { a.btn.secondary data-cancel href={"/items/" (id)} { (text) } }
}

fn delete_panel(index: &Index, item: &Item, hash: Hash, user: &SignedIn) -> Html {
    html! {
        details.delete-ask {
            summary { "Delete…" }
            (delete_question(index, item, hash, user))
        }
    }
}

fn delete_question(index: &Index, item: &Item, hash: Hash, user: &SignedIn) -> Html {
    html! {
        p { "Delete this item? This cannot be undone." }
        @for (name, mode, caption) in [("subtree", DeleteMode::Subtree, "Delete subtree"), ("reparent", DeleteMode::Reparent, "Delete and reparent children")] {
            @let ids = affected(index, item.id, mode);
            section.delete-mode { h3 { (caption) }
                p { "Affected items:" } (links(index, &ids))
                form method="post" action={"/items/" (item.id) "/delete"} {
                    (layout::version_fields(user, hash))
                    input type="hidden" name="versions" value=(digest(index, &ids));
                    (layout::button_row(vec![html! { button.danger name="mode" value=(name) { "Confirm: " (caption) } }]))
                }
            }
        }
    }
}

fn header_actions(index: &Index, item: &Item, hash: Hash, user: &SignedIn) -> Html {
    html! {
        div.item-actions-bar data-item-actions {
            a.btn href={"/items/" (item.id) "/edit"} { "Edit" }
            (layout::pop(
                html! { span aria-hidden="true" { "⋯" } span.sr-only { "More actions" } },
                html! { (delete_panel(index, item, hash, user)) },
                false,
            ))
        }
    }
}

fn parent_row(
    index: &Index,
    item: &Item,
    hash: Hash,
    user: &SignedIn,
    draft: Option<&Draft>,
) -> Html {
    let path = format!("/items/{}", item.id);
    let current = item.parent.map(|id| id.to_string()).unwrap_or_default();
    let typed = draft.and_then(|d| match &d.typed {
        Typed::Parent(parent) => Some((d, parent.as_str())),
        _ => None,
    });
    let version = |hash: Hash| typed.map_or_else(|| hash.to_string(), |(d, _)| d.version(hash));
    let value = html! {
        @if let Some(p) = item.parent.and_then(|p| index.get(&p)) { (layout::item_ref(index, p)) } @else { "Root" }
        div.item-actions {
            @for (action, symbol, peer) in [("up", "↑", peers(index, item)[0]), ("down", "↓", peers(index, item)[1])] {
                @if let Some(peer) = peer {
                    form data-protect-focus method="post" action={(path) "/move"} {
                        (layout::version_fields(user, hash))
                        input type="hidden" name="neighbour" value=(peer);
                        input type="hidden" name="parent" value=(&current);
                        button.secondary.small name="action" value=(action) aria-label={"Move " (action)} { (symbol) }
                    }
                }
            }
        }
    };
    let tree = ParentTree {
        index,
        name: "parent",
        chosen: typed.map_or(current.as_str(), |(_, p)| p),
        exclude: Some(item.id),
        query: "",
        place: Place::Item,
    };
    let panel = html! {
        form.ptree-form method="post" action={(path) "/move"} data-draft[typed.is_some()] data-unsaved[typed.is_some()] {
            (layout::csrf_field(user)) (layout::version_field(&version(hash), None))
            @if let Some((d, _)) = typed { (d.alert()) }
            (parent_tree(&tree))
            p.ptree-wider { a href={(path) "/move"} { "Wider view" } }
            (layout::button_row(vec![
                html! { button name="action" value="to" disabled[!can_move(&tree)] { @if typed.is_some_and(|(d, _)| d.status == StatusCode::CONFLICT) { "Apply to current version" } @else { "Move" } } },
                cancel_link(item.id, "Cancel"),
            ]))
        }
    };
    layout::side_row(
        "Parent",
        value,
        Some(layout::pop(pencil("Change parent"), panel, typed.is_some())),
    )
}

fn state_row(
    index: &Index,
    item: &Item,
    todo: &noted_core::Todo,
    hash: Hash,
    user: &SignedIn,
    draft: Option<&Draft>,
) -> Html {
    let typed = draft.and_then(|d| match &d.typed {
        Typed::State(action) => Some((d, action.as_str())),
        _ => None,
    });
    let cancelled = todo.state == noted_core::TodoState::Cancelled;
    let (action, caption, question) = match typed {
        Some((_, action)) => (action, "", ""),
        None if cancelled => ("reopen", "Reopen", "Reopen this todo?"),
        None => ("cancel", "Cancel todo", "Cancel this todo?"),
    };
    let version = typed.map_or_else(|| hash.to_string(), |(d, _)| d.version(hash));
    let panel = html! {
        form data-state-form data-draft[typed.is_some()] data-unsaved[typed.is_some()] method="post" action={"/items/" (item.id) "/state"} {
            (layout::csrf_field(user)) (layout::version_field(&version, None))
            @if let Some((d, action)) = typed {
                (d.alert())
                p { @match action { "cancel" => "You cancelled the todo", "reopen" => "You reopened the todo", _ => "Unrecognized state change" } }
                input type="hidden" name="action" value=(action);
                (layout::button_row(vec![
                    html! { button { @if d.status == StatusCode::CONFLICT { "Apply to current version" } @else { "Save" } } },
                    cancel_link(item.id, "Close"),
                ]))
            } @else {
                p { (question) }
                (layout::button_row(vec![
                    html! { button.danger[!cancelled] name="action" value=(action) { (caption) } },
                    cancel_link(item.id, "Close"),
                ]))
            }
        }
    };
    layout::side_row(
        "State",
        html! { @if let Some(state) = index.get(&item.id).and_then(layout::work_state) { (layout::state_badge(state)) } },
        Some(layout::pop(pencil("Change state"), panel, typed.is_some())),
    )
}

fn labels_row(
    index: &Index,
    item: &Item,
    hash: Hash,
    user: &SignedIn,
    defs: &BTreeMap<String, noted_core::LabelDef>,
    draft: Option<&Draft>,
) -> Html {
    let typed = draft.and_then(|d| match &d.typed {
        Typed::Labels { label, was, new } => Some((d, label, was, new)),
        _ => None,
    });
    let mut names: BTreeSet<String> = index.labels().into_iter().map(|l| l.name).collect();
    names.extend(defs.keys().cloned());
    names.extend(item.tags.iter().cloned());
    if let Some((_, label, _, new)) = typed {
        names.extend(label.iter().cloned());
        names.extend(Some(new.clone()).filter(|n| !n.is_empty()));
    }
    let picked = |name: &str| match typed {
        Some((_, label, _, new)) => label.iter().any(|l| l == name) || new == name,
        None => item.tags.iter().any(|t| t == name),
    };
    let options: Vec<_> = names
        .iter()
        .map(|name| layout::PickOption {
            value: name,
            label: layout::label_pill(name, defs.get(name), None),
            picked: picked(name),
        })
        .collect();
    let was: Vec<&str> = match typed {
        Some((_, _, was, _)) => was.iter().map(String::as_str).collect(),
        None => item.tags.iter().map(String::as_str).collect(),
    };
    let version = typed.map_or_else(|| hash.to_string(), |(d, ..)| d.version(hash));
    let panel = html! {
        form method="post" action={"/items/" (item.id) "/labels"} data-draft[typed.is_some()] data-unsaved[typed.is_some()] {
            (layout::csrf_field(user)) (layout::version_field(&version, None))
            @if let Some((d, ..)) = typed { (d.alert()) }
            (layout::picker("label", &options, true, layout::PickKind::Own { was: &was, new_field: Some("new") }))
            (layout::button_row(vec![
                html! { button { @if typed.is_some_and(|(d, ..)| d.status == StatusCode::CONFLICT) { "Apply to current version" } @else { "Save" } } },
                cancel_link(item.id, "Cancel"),
            ]))
        }
    };
    layout::side_row(
        "Labels",
        html! { @if item.tags.is_empty() { "None" } @else { (layout::labels(&item.tags, defs)) } },
        Some(layout::pop(pencil("Edit labels"), panel, typed.is_some())),
    )
}

fn due_row(
    item: &Item,
    todo: &noted_core::Todo,
    hash: Hash,
    user: &SignedIn,
    draft: Option<&Draft>,
) -> Html {
    let typed = draft.and_then(|d| match &d.typed {
        Typed::Due(due) => Some((d, due.as_str())),
        _ => None,
    });
    let stored = todo.due.map(|d| d.to_string()).unwrap_or_default();
    let issue = typed.map(|(d, _)| Issue(d.status, d.reason.clone()));
    let version = typed.map_or_else(|| hash.to_string(), |(d, _)| d.version(hash));
    let panel = due_form(
        user,
        item.id,
        &version,
        typed.map_or(stored.as_str(), |(_, due)| due),
        issue.as_ref(),
    );
    layout::side_row(
        "Due",
        html! { @if todo.due.is_some() { (layout::due_date(todo.due, layout::today())) } @else { "No due date" } },
        Some(layout::pop(
            pencil("Change due date"),
            panel,
            typed.is_some(),
        )),
    )
}

/// What the cards of the Resources panel are drawn from.
struct Cards<'a> {
    user: &'a SignedIn,
    item: &'a Item,
    hash: Hash,
    markdown: &'a MarkdownPage<'a>,
    descriptions: BTreeMap<Hash, Option<noted_core::BlobMeta>>,
    /// The blobs of the item's files whose bytes are in this store.
    present: BTreeSet<Hash>,
    /// Whether a blob that is missing here is fetched from the remote when it is asked for.
    fetchable: bool,
    draft: Option<&'a Draft>,
}

impl Cards<'_> {
    /// The refused Attach form, if that is what `draft` holds.
    fn attach_draft(&self) -> Option<&Draft> {
        self.draft
            .filter(|d| matches!(d.typed, Typed::Attach { .. }))
    }

    /// The refused Edit form of the resource `rid`, if that is what `draft` holds.
    fn edit_draft(&self, rid: &str) -> Option<(&Draft, Option<&str>, Option<&str>)> {
        let d = self.draft?;
        match &d.typed {
            Typed::ResourceEdit {
                resource,
                url,
                title,
            } if resource == rid => Some((d, url.as_deref(), title.as_deref())),
            _ => None,
        }
    }

    /// The refused Delete form of the resource `rid`, if that is what `draft` holds.
    fn delete_draft(&self, rid: &str) -> Option<&Draft> {
        let d = self.draft?;
        match &d.typed {
            Typed::ResourceDelete { resource } if resource == rid => Some(d),
            _ => None,
        }
    }

    fn edit_pop(&self, r: &noted_core::Resource) -> Html {
        let item = self.item;
        let typed = self.edit_draft(&r.id);
        let version = typed.map_or_else(|| self.hash.to_string(), |(d, ..)| d.version(self.hash));
        let url = typed.and_then(|(_, url, _)| url).unwrap_or(&r.url);
        let title = typed
            .and_then(|(_, _, title)| title)
            .unwrap_or_else(|| r.title.as_deref().unwrap_or_default());
        let conflict = typed.is_some_and(|(d, ..)| d.status == StatusCode::CONFLICT);
        let panel = html! {
            form method="post" action={"/items/" (item.id) "/resources/" (&r.id)} data-draft[typed.is_some()] data-unsaved[typed.is_some()] {
                (layout::csrf_field(self.user)) (layout::version_field(&version, None))
                @if let Some((d, ..)) = typed { (d.alert()) }
                @if r.kind() == ResourceKind::Link {
                    label { "Address" input name="url" type="url" value=(url) required autofocus[typed.is_some()]; }
                }
                label { "Title" input name="title" value=(title) autofocus[typed.is_some() && r.kind() == ResourceKind::File]; }
                @if r.archive.is_some() { p.resource-hint { "Changing the address removes the archived copy." } }
                (layout::button_row(vec![
                    html! { button { @if conflict { "Apply to current version" } @else { "Save" } } },
                    card_cancel(item.id),
                ]))
            }
        };
        layout::pop(html! { "Edit" }, panel, typed.is_some())
    }

    fn delete_pop(&self, r: &noted_core::Resource) -> Html {
        let item = self.item;
        let typed = self.delete_draft(&r.id);
        let version = typed.map_or_else(|| self.hash.to_string(), |d| d.version(self.hash));
        let panel = html! {
            form method="post" action={"/items/" (item.id) "/resources/" (&r.id) "/delete"} data-draft[typed.is_some()] data-unsaved[typed.is_some()] {
                (layout::csrf_field(self.user)) (layout::version_field(&version, None))
                @if let Some(d) = typed { (d.alert()) }
                @match r.kind() {
                    ResourceKind::File => { p { "Remove this file? The file stays in the store." } },
                    ResourceKind::Repository => { p { "Remove this repository from the item? A clone on a device stays there." } },
                    ResourceKind::Link => { p { "Remove this link?" } },
                }
                (layout::button_row(vec![
                    html! { button.danger autofocus[typed.is_some()] { "Delete" } },
                    card_cancel(item.id),
                ]))
            }
        };
        layout::pop(html! { "Delete" }, panel, typed.is_some())
    }

    fn attach_pop(&self) -> Html {
        let item = self.item;
        let typed = self.attach_draft();
        let version = typed.map_or_else(|| self.hash.to_string(), |d| d.version(self.hash));
        let title = match typed.map(|d| &d.typed) {
            Some(Typed::Attach { title }) => title.as_deref().unwrap_or_default(),
            _ => "",
        };
        let panel = html! {
            form method="post" action={"/items/" (item.id) "/files"} enctype="multipart/form-data" data-upload data-draft[typed.is_some()] data-unsaved[typed.is_some()] {
                (layout::csrf_field(self.user)) (layout::version_field(&version, None))
                @if let Some(d) = typed { (d.alert()) }
                label { "Title" input name="title" value=(title) placeholder="Name; empty: the file's name"; }
                label { "File" input type="file" name="file" required autofocus[typed.is_some()]; }
                p.resource-hint { "Up to " (noted_core::limits::MAX_BLOB_BYTES >> 20) " MiB" }
                (layout::button_row(vec![html! { button { "Attach file" } }, card_cancel(item.id)]))
            }
        };
        layout::pop(html! { "Attach file" }, panel, typed.is_some())
    }

    /// The card of a file resource: kind, name, type and size from the stored description, and
    /// the buttons. Nothing is promised that the bytes cannot keep (§10.2 "Resources").
    fn file_card(&self, i: usize, r: &noted_core::Resource, file: Hash) -> Html {
        let item = self.item;
        let description = self.descriptions.get(&file).and_then(|d| d.as_ref());
        let present = self.present.contains(&file);
        let name = r
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| {
                description
                    .and_then(|d| d.file_name.as_deref())
                    .map(ops::clean_file_name)
            })
            .unwrap_or_else(|| "file".to_owned());
        let can_open = present || (self.fetchable && description.is_some());
        html! {
            li.card.resource id={"resource-" (&r.id)} data-file=(file) {
                div.resource-head {
                    span.resource-kind { "File" }
                    div.resource-title {
                        span.resource-name { (name) }
                        p.resource-meta {
                            @if let Some(meta) = description {
                                (files::type_word(&meta.media_type)) " · " (files::size_text(meta.size))
                                @if !can_open { " · not here yet" }
                            } @else { "not here yet" }
                        }
                    }
                }
                @if let Some(note) = &r.note { div.markdown {
                    (Html::from_already_escaped(self.markdown.render(note, Some(&format!("resource:{i}")))))
                } }
                div.resource-actions data-resource-actions {
                    @if can_open {
                        a.btn.secondary.small href={"/blobs/" (file)} target="_blank" rel="noopener noreferrer" { "Open" }
                        a.btn.secondary.small href={"/blobs/" (file)} download { "Download" }
                    }
                    a.btn.secondary.small href={"/items/" (item.id) "/resources/" (&r.id) "/note"} { "Note" }
                    (self.edit_pop(r))
                    (self.delete_pop(r))
                }
            }
        }
    }

    /// What `pages/repositories.rs` draws its cards and pop-overs from.
    fn repository_view(&self) -> repositories::View<'_> {
        repositories::View {
            user: self.user,
            item: self.item,
            hash: self.hash,
            markdown: self.markdown,
            draft: self.draft,
        }
    }

    fn card(&self, i: usize, r: &noted_core::Resource) -> Html {
        match (r.kind(), r.file) {
            (ResourceKind::File, Some(file)) => return self.file_card(i, r, file),
            (ResourceKind::Repository, _) => {
                return repositories::card(&self.repository_view(), i, r, self.delete_pop(r));
            }
            _ => {}
        }
        let item = self.item;
        let url = url::Url::parse(&r.url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"));
        let host = url
            .as_ref()
            .and_then(|url| url.host_str())
            .unwrap_or_default();
        let title = r.title.as_deref().filter(|s| !s.trim().is_empty());
        let name = title.unwrap_or(if host.is_empty() { &r.url } else { host });
        let description = r.archive.and_then(|a| self.descriptions.get(&a)?.as_ref());
        html! {
            li.card.resource id={"resource-" (&r.id)} {
                div.resource-head {
                    span.resource-kind { "Link" }
                    div.resource-title {
                        span.resource-name { (name) }
                        p.resource-meta {
                            @if !host.is_empty() { (host) " · " }
                            @if r.archive.is_some() {
                                "archived"
                                @if let Some(at) = r.archived_at { " " (layout::timestamp(at)) }
                                @if let Some(meta) = description { " · " (meta.size) " bytes · " (&meta.media_type) }
                                @else { " · archive description unavailable" }
                            } @else { "Not archived" }
                        }
                    }
                }
                @if let Some(note) = &r.note { div.markdown {
                    (Html::from_already_escaped(self.markdown.render(note, Some(&format!("resource:{i}")))))
                } }
                div.resource-actions data-resource-actions {
                    @if let Some(url) = &url { a.btn.secondary.small href=(url.as_str()) target="_blank" rel="noopener noreferrer" { "Open" } }
                    @if let Some(archive) = r.archive { a.btn.secondary.small href={"/blobs/" (archive)} { "Archived copy" } }
                    @else { form method="post" action={"/items/" (item.id) "/resources/" (&r.id) "/archive"} {
                        (layout::version_fields(self.user, self.hash)) button.btn.secondary.small { "Archive" }
                    } }
                    a.btn.secondary.small href={"/items/" (item.id) "/resources/" (&r.id) "/note"} { "Note" }
                    (self.edit_pop(r))
                    (self.delete_pop(r))
                }
            }
        }
    }
}

fn resources(
    store: &Store,
    item: &Item,
    hash: Hash,
    user: &SignedIn,
    markdown: &MarkdownPage<'_>,
    draft: Option<&Draft>,
) -> Result<Html, PageError> {
    let mut descriptions = BTreeMap::new();
    let present: BTreeSet<Hash> = item
        .resources
        .iter()
        .filter_map(|r| r.file)
        .filter(|hash| store.has_blob(hash))
        .collect();
    let fetchable = item
        .resources
        .iter()
        .filter_map(|r| r.file)
        .any(|hash| !present.contains(&hash))
        && noted_core::config::LocalConfig::load(store.dir())
            .ok()
            .and_then(|local| local.remote)
            .is_some_and(|remote| remote.blobs == noted_core::config::BlobPolicy::Lazy);
    for hash in item
        .resources
        .iter()
        .flat_map(|r| r.archive.into_iter().chain(r.file))
    {
        if let std::collections::btree_map::Entry::Vacant(entry) = descriptions.entry(hash) {
            let description = match store.blob_meta(&hash) {
                Err(
                    noted_core::StoreError::Invalid { .. }
                    | noted_core::StoreError::TooLarge { .. },
                ) => None,
                result => result?,
            };
            entry.insert(description);
        }
    }
    let gone = draft.filter(|d| match &d.typed {
        Typed::ResourceEdit { resource, .. }
        | Typed::ResourceDelete { resource }
        | Typed::Repository {
            resource: Some(resource),
            ..
        } => item.resource(resource).is_none(),
        _ => false,
    });
    let cards = Cards {
        user,
        item,
        hash,
        markdown,
        descriptions,
        present,
        fetchable,
        draft,
    };
    Ok(html! {
        section.card id="resources" {
            h2 { "Resources" }
            @if let Some(d) = gone {
                (d.alert())
                p { "This resource is gone. Nothing was saved; what you typed is below." }
                (d.typed.summary(d.hash.as_deref()))
            }
            ul.resources data-resource-list {
                @for (i, r) in item.resources.iter().enumerate() { (cards.card(i, r)) }
                @if item.resources.is_empty() { li.resource-empty { "No resources yet." } }
            }
            div.resource-add {
                (layout::pop(html! { "Add link" }, resource_form(user, item.id, hash, None), false))
                (cards.attach_pop())
                (repositories::add_pop(&cards.repository_view()))
            }
        }
    })
}
fn activity(
    store: &Store,
    item: &Item,
    index: &Index,
    defs: &BTreeMap<String, noted_core::LabelDef>,
) -> Result<Html, PageError> {
    let events = store
        .read(&noted_core::DocPath::events(&item.id))?
        .map(|(b, _)| noted_core::events::parse(&b))
        .unwrap_or_default();
    Ok(activity::timeline(
        item,
        &events,
        index,
        defs,
        &jiff::ZonedDateTime::now(),
    ))
}

fn detail(
    store: &Store,
    index: &Index,
    item: &Item,
    hash: Hash,
    user: &SignedIn,
    show: Option<&ShowQuery>,
    draft: Option<&Draft>,
) -> Result<Html, PageError> {
    let workflows = WorkflowOptions::load(store)?;
    let defs = &workflows.config.labels;
    let ctx = RenderCtx {
        budget: &std::cell::RefCell::new(crate::render::page_budget()),
        index,
        resources: &item.resources,
    };
    let page = MarkdownPage::new(ctx);
    // As the editor preview does: HTML parsing drops a literal NUL, so it shows as U+FFFD.
    let markdown = page.render(&item.body.replace('\0', "\u{fffd}"), None);
    let workflow_name = item
        .todo
        .as_ref()
        .and_then(|t| t.workflow.as_deref())
        .map_or("None", |slug| {
            workflows
                .templates
                .iter()
                .find(|(s, _)| s == slug)
                .map_or(slug, |(_, w)| &w.name)
        });
    let children = index.children(&item.id);
    let backlinks = index.backlinks(&item.id).len();
    let subtree = index.rollup(&item.id);
    let side = html! {
        div data-item-values {
            @if let Some(todo) = &item.todo { (state_row(index, item, todo, hash, user, draft)) }
            (labels_row(index, item, hash, user, defs, draft))
            @if let Some(todo) = &item.todo { (due_row(item, todo, hash, user, draft)) }
            (parent_row(index, item, hash, user, draft))
            @if item.todo.is_some() { (layout::side_row("Workflow", html! { (workflow_name) }, None)) }
            @if let Some(todo) = &item.todo {
                (layout::side_row("Progress", html! { (layout::progress(todo.progress())) }, None))
            } @else if subtree.total != 0 {
                (layout::side_row("Progress", html! { (layout::progress(subtree)) }, None))
            }
            (layout::side_row("Created", html! { (layout::timestamp(item.created)) }, None))
            (layout::side_row("Updated", html! { (layout::timestamp(item.updated)) }, None))
            (layout::side_row("Linked here", html! { a href="#linked-items" { (backlinks) @if backlinks == 1 { " item" } @else { " items" } } }, None))
        }
        p.side-link { a href={"/items?root=" (item.id)} { "Open in Items" } }
    };
    Ok(html! {
        article.item-content data-item=(item.id) data-hash=(hash) {
            header.item-heading data-item-heading {
                (layout::breadcrumb(index,&item.id,&item.title))
                @if show.is_some() { h1 { (&item.title) } }
                div.item-toolbar {
                    (layout::kind_glyph(item.kind))
                    @if let Some(state) = index.get(&item.id).and_then(layout::work_state) { (layout::state_badge(state)) }
                    (layout::labels(&item.tags, defs))
                }
                (header_actions(index, item, hash, user))
            }
            div.item-columns {
                div.item-main {
                    section.markdown.card data-item-body aria-label="Description" { @if markdown.trim().is_empty() { p { "No description yet" } } (Html::from_already_escaped(markdown)) }
                    @if let Some(todo) = &item.todo { div.item-stages.card {
                        div.stage-origin {
                            p { @if todo.workflow.is_some() { "Started from workflow " (workflow_name) } @else { "Own stages" } }
                            a.btn.secondary href={"/items/" (item.id) "/workflow"} { "Edit stages" }
                        }
                        (stages::stage_controls(user,item,hash,show.and_then(|q| q.stage.as_deref()), &ctx))
                    } }
                    section.children.card { div id="child-items" data-child-items { h2 { "Child items · " (children.len()) }
                        @if subtree.total != 0 { label.progress-label.subtree-progress data-subtree-progress { "This subtree: " (layout::progress(subtree)) } }
                        (links(index,children))
                        @if children.iter().any(|id| index.rollup(id).total > 0) { a href={"/board?parent=" (item.id)} { "Board of this subtree" } }
                        }
                        @for (kind, caption) in [("note", "Add child note"), ("todo", "Add child todo")] {
                            details data-protect-open { summary { (caption) }
                                form method="post" action="/items" {
                                    (layout::csrf_field(user))
                                    input type="hidden" name="parent" value=(item.id);
                                    input type="hidden" name="child" value="true";
                                    input type="hidden" name="kind" value=(kind);
                                    label { "Title" input name="title" required; }
                                    @if kind == "todo" { (workflows.select(None)) }
                                    button { (caption) } a.btn.secondary href={"/items/" (item.id)} { "Cancel" }
                                }
                            }
                        }
                    }
                    section.card id="linked-items" data-linked-items { h2 { "Linked items" } h3 { "Links from this item" } (links(index,index.links(&item.id)))
                        div.backlinks { h3 { "Backlinks" } (links(index,index.backlinks(&item.id))) }
                    }
                    (resources(store,item,hash,user,&page,draft)?)
                    (activity(store,item,index,defs)?)
                }
                (layout::sidebar(side))
            }
        }
        (layout::toast(html! {}, None))
    })
}
/// Optional stage entry to open on the item page.
#[derive(Debug, Default, Deserialize)]
pub struct ShowQuery {
    pub stage: Option<String>,
}

/// Show an item with navigation and ordinary action forms.
pub async fn show(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    Query(query): Query<ShowQuery>,
) -> Result<Response, PageError> {
    render_item(state, user, id(&raw)?, query, StatusCode::OK, None).await
}

/// Renders the current item, with the panel of a refused row form open when `draft` is given.
pub(super) async fn render_item(
    state: AppState,
    user: SignedIn,
    id: ItemId,
    query: ShowQuery,
    status: StatusCode,
    draft: Option<Draft>,
) -> Result<Response, PageError> {
    let dashboard = state.dashboard();
    state
        .blocking(move |store, index| {
            item_response(
                store,
                index,
                &user,
                dashboard,
                id,
                &query,
                status,
                draft.as_ref(),
            )
        })
        .await
}

/// The item page for a store that a handler already holds (see [`render_item`]).
#[allow(clippy::too_many_arguments)] // one call per refused form; a struct would only rename them
pub(super) fn item_response(
    store: &Store,
    index: &Index,
    user: &SignedIn,
    dashboard: layout::Dashboard,
    id: ItemId,
    query: &ShowQuery,
    status: StatusCode,
    draft: Option<&Draft>,
) -> Result<Response, PageError> {
    let (item, hash) = match (load(store, id), draft) {
        (Err(PageError::NotFound), Some(_)) if status != StatusCode::CONFLICT => {
            return Err(PageError::NotFound);
        }
        (Err(e), Some(draft)) if unavailable(&e) => {
            return Ok(page(
                false,
                layout::Tab::Items,
                "Item unavailable",
                user,
                dashboard,
                status,
                html! {
                    p { "Item " code { (id) } " no longer exists or cannot be read. The change was not saved." }
                    (draft.typed.summary(draft.hash.as_deref()))
                    a href="/items" { "Back to Items" }
                },
            ));
        }
        (result, _) => result?,
    };
    Ok((
        status,
        layout::item_page(
            &layout::Layout {
                editor: false,
                title: &item.title,
                tab: Some(layout::Tab::Items),
                user: Some(user),
                store: dashboard,
            },
            detail(store, index, &item, hash, user, Some(query), draft)?,
        ),
    )
        .into_response())
}

impl Typed {
    /// The typed values of a refused form of an item that is gone, kept in a form whose only
    /// button is off, so they stay on the page and nothing can post them.
    fn summary(&self, hash: Option<&str>) -> Html {
        let shown = |name: &str, values: &[String]| {
            html! { @for v in values { input type="text" readonly name=(name) value=(v); } }
        };
        let one = |name: &str, value: &str| shown(name, &[value.to_owned()]);
        html! {
            form.card data-draft data-unsaved {
                @if let Some(hash) = hash { input type="hidden" name="hash" value=(hash); }
                @match self {
                    Self::State(action) => { label { "State change" (one("action", action)) } },
                    Self::Labels { label, was, new } => {
                        label { "Labels" (shown("label", label)) }
                        label { "Labels when shown" (shown("was", was)) }
                        @if !new.is_empty() { label { "New label" (one("new", new)) } }
                    },
                    Self::Due(due) => { label { "Due" (one("due", due)) } },
                    Self::Parent(parent) => { label { "Parent" (one("parent", parent)) } },
                    Self::ResourceEdit { url, title, .. } => {
                        @if let Some(url) = url { label { "Address" (one("url", url)) } }
                        @if let Some(title) = title { label { "Title" (one("title", title)) } }
                    },
                    Self::ResourceDelete { resource } => { label { "Remove the resource" (one("resource", resource)) } },
                    Self::Attach { title } => {
                        @if let Some(title) = title { label { "Title" (one("title", title)) } }
                    },
                    Self::Repository { form, .. } => {
                        label { "Address" (one("address", &form.address)) }
                        @if !form.branch.is_empty() { label { "Branch or tag" (one("branch", &form.branch)) } }
                        @if !form.title.is_empty() { label { "Title" (one("title", &form.title)) } }
                        @if !form.note.is_empty() { label { "Note" textarea readonly name="note" { "\n" (field_text(&form.note, form.escaped_text).0) } } }
                    },
                }
                button disabled { "Save" }
            }
        }
    }
}

fn placement(index: &Index, item: &Item, form: &MoveForm) -> Result<Placement, Issue> {
    match form.action.as_str() {
        "to" => Ok(Placement::Last(parent(&form.parent)?)),
        "up" | "down" => {
            let peer: ItemId = form
                .neighbour
                .parse()
                .map_err(|_| Issue::invalid("invalid neighbour"))?;
            let original_parent = parent(&form.parent)?;
            if item.parent != original_parent
                || !index
                    .get(&peer)
                    .is_some_and(|e| e.parent == original_parent)
            {
                return Err(Issue::stale());
            }
            Ok(if form.action == "up" {
                Placement::Before(peer)
            } else {
                Placement::After(peer)
            })
        }
        _ => Err(Issue::invalid("invalid move action")),
    }
}
pub(super) fn current_version(item: &Item, attributes: Html) -> Html {
    html! {
        section.card {
            h2 { "Current version" }
            dl.values {
                @if !item.title.is_empty() { dt { "Title" } dd { (&item.title) } }
                @if !item.tags.is_empty() { dt { "Tags" } dd { (item.tags.join(", ")) } }
                @if let Some(due) = item.todo.as_ref().and_then(|t| t.due) { dt { "Due" } dd { (due) } }
                @if !item.body.is_empty() { dt { "Body" } dd { pre { "\n" @if item.body.contains('\0') { (escape_nuls(&item.body)) } @else { (&item.body) } } } }
                (attributes)
            }
        }
    }
}
fn action_error(issue: &Issue, item: &Item, current: Html, draft: Html) -> Html {
    html! {
        p.errors role="alert" { (&issue.1) }
        @if issue.0 == StatusCode::CONFLICT { (current_version(item, current)) }
        (draft) a.btn.secondary href={"/items/" (item.id)} { "Back to item" }
    }
}
fn save_move(
    s: &Store,
    index: &Index,
    id: ItemId,
    form: &MoveForm,
    user: &SignedIn,
    dashboard: layout::Dashboard,
) -> Result<Response, PageError> {
    let (item, hash) = load(s, id)?;
    let issue =
        match expected(&form.hash, hash).and_then(|h| Ok((h, placement(index, &item, form)?))) {
            // "Move" to the parent the item has (the version was checked above): nothing to
            // write, and `Placement::Last` would send it to the end of its siblings.
            Ok((_, Placement::Last(wanted))) if wanted == item.parent => return Ok(redirect(id)),
            Ok((hash, place)) => {
                match ops::move_item(s, index, &id, place, Expect::Hash(hash), &user.actor) {
                    Ok(_) => return Ok(redirect(id)),
                    Err(e) => Issue::op(e)?,
                }
            }
            Err(e) => e,
        };
    let draft = Draft {
        status: issue.0,
        reason: issue.1,
        hash: form.hash.clone(),
        typed: Typed::Parent(form.parent.clone()),
    };
    item_response(
        s,
        index,
        user,
        dashboard,
        id,
        &ShowQuery::default(),
        draft.status,
        Some(&draft),
    )
}
/// Move to a parent or before/after the sibling identified by the rendered control.
pub async fn move_item(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    CsrfForm(form): CsrfForm<MoveForm>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(
            move |s, index| match save_move(s, index, id, &form, &user, dashboard.clone()) {
                Err(e)
                    if unavailable(&e) && form
                        .hash
                        .as_deref()
                        .is_some_and(|h| h.parse::<Hash>().is_ok()) =>
                {
                    Ok(page(
                        false,
                        layout::Tab::Items,
                        "Move item",
                        &user,
                        dashboard,
                        StatusCode::CONFLICT,
                        html! {
                            p role="alert" { "This item no longer exists or cannot be read. The move was not saved." }
                            h2 { "Submitted move" }
                            input type="hidden" name="hash" value=[form.hash.as_deref()];
                            a.btn.secondary href="/items" { "Back to Items" }
                            p { "Action: " (form.action) }
                            h3 { "Destination parent" }
                            div inert {
                                (parent_tree(&ParentTree {
                                    index,
                                    name: "parent",
                                    chosen: &form.parent,
                                    exclude: Some(id),
                                    query: "",
                                    place: Place::Item,
                                }))
                            }
                            @if !form.neighbour.is_empty() { p { "Neighbour: " (parent_title(index,&form.neighbour)) } }
                        },
                    ))
                }
                result => result,
            },
        )
        .await
}
/// Delete only the versions covered by the submitted confirmation.
pub async fn delete(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    CsrfForm(form): CsrfForm<DeleteForm>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |s, index| {
            let entry = index.get(&id).ok_or(PageError::NotFound)?;
            let mode = match form.mode.as_str() {
                "reparent" => Ok(DeleteMode::Reparent),
                "subtree" => Ok(DeleteMode::Subtree),
                _ => Err(Issue::invalid("invalid deletion mode")),
            };
            let issue = match mode.and_then(|m| {
                let versions: Hash = form
                    .versions
                    .parse()
                    .map_err(|_| Issue::invalid("invalid confirmation versions"))?;
                expected(&form.hash, entry.hash)?;
                if versions != digest(index, &affected(index, id, m)) {
                    Err(Issue::stale())
                } else {
                    Ok(m)
                }
            }) {
                Ok(m) => match ops::delete_item(s, index, &id, m, &user.actor) {
                    Ok(_) => return Ok(Redirect::to("/items").into_response()),
                    Err(e) => Issue::op(e)?,
                },
                Err(e) => e,
            };
            let (item, hash) = load(s,id)?;
            let ids = affected(index,id,if form.mode == "subtree" {DeleteMode::Subtree} else {DeleteMode::Reparent});
            let draft = html! { form.card data-unsaved method="post" action={"/items/" (id) "/delete"} {
                (layout::version_fields(&user,hash)) input type="hidden" name="versions" value=(digest(index,&ids));
                p { "Submitted deletion: " (&form.mode) } div.children { "Affected items:" (links(index,&ids)) }
                button.danger name="mode" value=(&form.mode) { @if issue.0 == StatusCode::CONFLICT { "Apply to current version" } @else { "Delete" } }
            } };
            Ok(page(false, layout::Tab::Items,&item.title,&user,dashboard,issue.0,action_error(&issue,&item,html!{},draft)))
        })
        .await
}

#[cfg(test)]
mod activity_tests {
    use super::*;

    #[tokio::test]
    async fn item_timeline_counts_label_events() {
        let browser = crate::app::dashboard_forms::Browser::new().await;
        let id = id("01M9SY6DNVZS8JAG15ZS5YMNRZ").unwrap();
        ops::set_labels(
            &browser.store,
            &id,
            &["tested".into()],
            &[],
            Expect::Any,
            "fixture",
        )
        .unwrap();
        let doc = browser.get(&format!("/items/{id}")).await;
        assert_eq!(
            doc.select("[data-activity-count]").text().as_ref(),
            "Activity · 5"
        );
        assert!(
            doc.select("[data-activity-list] li")
                .first()
                .select("a[href='/labels/tested']")
                .exists()
        );
    }
}

#[cfg(test)]
mod archive_admission {
    use super::*;

    #[test]
    fn archive_forms_share_slots_and_plain_links_do_not_need_one() {
        let archive = ResourceAction::Archive("fixture".into(), ArchiveForm::default());
        let add = ResourceAction::Add(ResourceForm {
            archive: Some("on".into()),
            ..Default::default()
        });
        let plain = ResourceAction::Add(ResourceForm::default());
        let permits: Vec<_> = (0..noted_core::limits::ARCHIVE_MAX_CONCURRENT)
            .map(|_| archive.archive_slot().unwrap().unwrap())
            .collect();
        assert!(matches!(
            add.archive_slot(),
            Err(tokio::sync::TryAcquireError::NoPermits)
        ));
        assert!(matches!(
            archive.archive_slot(),
            Err(tokio::sync::TryAcquireError::NoPermits)
        ));
        assert!(plain.archive_slot().unwrap().is_none());
        drop(permits);
        assert!(add.archive_slot().unwrap().is_some());
    }
}

/// Resource note page.
pub async fn note_form(
    State(state): State<AppState>,
    user: SignedIn,
    Path((raw, rid)): Path<(String, String)>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |store, _| {
            let current = load(store, id)?;
            current.0.resource(&rid).ok_or(PageError::NotFound)?;
            Ok(note_page(&user, dashboard, id, &rid, Some(&current), None))
        })
        .await
}

/// Submitted fields for resource note.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct NoteForm {
    pub hash: String,
    pub text: String,
    pub escaped_text: bool,
}

fn note_page(
    user: &SignedIn,
    dashboard: layout::Dashboard,
    id: ItemId,
    rid: &str,
    snapshot: Option<&(Item, Hash)>,
    rejected: Option<(&NoteForm, &Issue)>,
) -> Response {
    let resource = snapshot.and_then(|(item, _)| item.resource(rid));
    let note = resource.and_then(|r| r.note.as_deref()).unwrap_or_default();
    let (text, escaped) = rejected.map_or_else(
        || field_text(note, false),
        |(f, _)| field_text(&f.text, f.escaped_text),
    );
    let status = rejected.map_or(StatusCode::OK, |(_, i)| i.0);
    let title = snapshot.map_or("Resource note", |(i, _)| &i.title);
    // Only the comparison shows a new version that the user can explicitly apply to.
    let version = snapshot
        .filter(|_| resource.is_some())
        .map(|(_, hash)| match rejected {
            Some((form, issue)) if issue.0 != StatusCode::CONFLICT => form.hash.clone(),
            _ => hash.to_string(),
        });
    let back = format!("/items/{id}#resource-{rid}");
    page(
        true,
        layout::Tab::Items,
        title,
        user,
        dashboard,
        status,
        html! {
            @if let Some((_, issue)) = rejected { p.errors role="alert" { (&issue.1) } }
            @if status == StatusCode::CONFLICT && resource.is_some() {
                section.card { h2 { "Current text" } pre { "\n" (field_text(note, false).0) } }
            }
            form.item-editor.editor-page.card data-draft data-unsaved[rejected.is_some()] method="post" action={"/items/" (id) "/resources/" (rid) "/note"} {
                (layout::csrf_field(user))
                @if let Some(version) = version { (layout::version_field(&version, None)) }
                @if escaped { input type="hidden" name="escaped_text" value="true"; span { (r"Use \0 for NUL and \\ for a backslash.") } }
                div.editor-bar {
                    div.editor-title {
                        nav.breadcrumb aria-label="Breadcrumb" { a href="/items" { "Items" }
                            @if let Some((item, _)) = snapshot { " " span aria-hidden="true" { "/" } " " a href={"/items/" (id)} { (&item.title) } }
                            @if let Some(resource) = resource { " " span aria-hidden="true" { "/" } " " span aria-current="page" { (repositories::name(resource)) } }
                        }
                        @if resource.is_none() { span.page-muted { "The current item or resource is unavailable" } }
                    }
                    span.editor-unsaved role="status" hidden[rejected.is_none()] { "● unsaved" }
                    div role="group" aria-label="Editor settings" {}
                    (layout::button_row(vec![
                        html! { button disabled[resource.is_none()] { @if status == StatusCode::CONFLICT { "Apply to current version" } @else { "Save" } } },
                        html! { a.btn.secondary data-cancel href=(&back) { "Cancel" } },
                    ]))
                }
                div.editor-grid {
                    (layout::editor_field(&layout::EditorField { name: "text", value: &text, label: "Resource note", preview: true, item: Some(&id), rows: 8 }))
                }
            }
        },
    )
}

/// Resource note page.
pub async fn set_note(
    State(state): State<AppState>,
    user: SignedIn,
    Path((raw, rid)): Path<(String, String)>,
    CsrfForm(form): CsrfForm<NoteForm>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |store, _| {
            let comparison = || match load(store, id) {
                Ok(snapshot) => Ok(Some(snapshot)),
                Err(e) if unavailable(&e) => Ok(None),
                Err(e) => Err(e),
            };
            let mut snapshot = comparison()?;
            let change = || -> Result<Option<(Hash, String)>, Issue> {
                let hash: Hash = form
                    .hash
                    .parse()
                    .map_err(|_| Issue::invalid("invalid item version"))?;
                let (item, _) = snapshot
                    .as_ref()
                    .filter(|(_, current)| *current == hash)
                    .ok_or_else(Issue::stale)?;
                let resource = item
                    .resource(&rid)
                    .ok_or_else(|| Issue::invalid("unknown resource"))?;
                let text = layout::submitted_text(&form.text, form.escaped_text)
                    .map_err(Issue::invalid)?;
                Ok((text != lf(resource.note.as_deref().unwrap_or_default()))
                    .then_some((hash, text)))
            };
            let saved = || Redirect::to(&format!("/items/{id}#resource-{rid}")).into_response();
            let issue = match change() {
                Ok(None) => return Ok(saved()),
                Ok(Some((hash, text))) => match ops::set_resource_note(
                    store,
                    &id,
                    &rid,
                    (!text.is_empty()).then_some(text),
                    Expect::Hash(hash),
                    &user.actor,
                ) {
                    Ok(_) => return Ok(saved()),
                    Err(e) => {
                        snapshot = comparison()?;
                        Issue::op(e)?
                    }
                },
                Err(issue) => issue,
            };
            Ok(note_page(
                &user,
                dashboard,
                id,
                &rid,
                snapshot.as_ref(),
                Some((&form, &issue)),
            ))
        })
        .await
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn resource_note_requires_native_session_and_csrf() {
        use crate::app::dashboard_forms::{Browser, Form};
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let b = Browser::new().await;
        let path = "/items/01M9SY6DNVZS8JAG15ZS5YMNRZ/resources/r8c1dn/note";
        for (method, code) in [("GET", 303), ("POST", 401)] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap();
            assert_eq!(b.app.clone().oneshot(request).await.unwrap().status(), code);
        }
        let doc = b.get(path).await;
        assert!(doc.select("form[action='/logout']").exists());
        let mut form = Form::read(doc.select("main"), "button");
        form.set("csrf", 0, "obviously-fake-wrong");
        b.post(&form, 403, false).await;
    }

    #[tokio::test]
    async fn refused_label_form_keeps_the_draft_inside_the_current_item_page() {
        use super::*;
        use crate::app::dashboard_forms::{Browser, text};
        use dom_query::Document;
        let browser = Browser::new().await;
        let id = id("01M9SY6DNVZS8JAG15ZS5YMNRZ").unwrap();
        let ordinary = browser.get(&format!("/items/{id}")).await;
        let user = SignedIn {
            actor: "fixture-editor".into(),
            csrf: ordinary
                .select("input[name=csrf]")
                .attr("value")
                .unwrap()
                .to_string(),
        };
        let submitted = Hash::of(b"observed revision");
        let current = ordinary
            .select("[data-item-values] input[name=hash]")
            .attr("value")
            .unwrap();
        assert_ne!(current.as_ref(), submitted.to_string());
        for (status, reason) in [
            (StatusCode::CONFLICT, "item changed"),
            (StatusCode::UNPROCESSABLE_ENTITY, "invalid label"),
        ] {
            let draft = Draft {
                status,
                reason: reason.into(),
                hash: Some(submitted.to_string()),
                typed: Typed::Labels {
                    label: vec!["typed & kept".into()],
                    was: vec!["other".into()],
                    new: "fresh".into(),
                },
            };
            let response = render_item(
                browser.state.clone(),
                user.clone(),
                id,
                ShowQuery::default(),
                status,
                Some(draft),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), status);
            let page = Document::from(text(response).await);
            let open = page.select("[data-side] details[data-pop][open]");
            assert_eq!(open.length(), 1);
            let form = open.select("form[data-unsaved]");
            assert_eq!(form.select("[role=alert]").text().as_ref(), reason);
            let ticked: Vec<_> = form
                .select("input[name=label][checked]")
                .iter()
                .filter_map(|n| n.attr("value").map(|v| v.to_string()))
                .collect();
            assert_eq!(ticked, ["fresh", "typed & kept"]);
            assert_eq!(
                form.select("input[name=was]").attr("value").as_deref(),
                Some("other")
            );
            assert_eq!(
                form.select("input[name=new]").attr("value").as_deref(),
                None
            );
            let version = if status == StatusCode::CONFLICT {
                current.to_string()
            } else {
                submitted.to_string()
            };
            assert_eq!(
                form.select("input[name=hash]").attr("value").as_deref(),
                Some(version.as_str())
            );
            assert_eq!(
                form.select("input[name=csrf]").attr("value").as_deref(),
                Some(user.csrf.as_str())
            );
            assert_eq!(page.select("form[data-unsaved]").length(), 1);
            for selector in ["main h1", "[data-item-body]", "#child-items"] {
                assert!(ordinary.select(selector).exists());
                assert_eq!(
                    page.select(selector).html(),
                    ordinary.select(selector).html()
                );
            }
            assert!(!ordinary.select("form[data-unsaved]").exists());
            assert_eq!(
                ordinary
                    .select("[data-side] details[data-pop][open]")
                    .length(),
                0
            );
        }
    }

    /// The draft that the Edit handler of a repository makes when the repository is deleted
    /// between its own read of the item and the op's check of the version: no post can reach this
    /// page now that the handler finds the repository first, so the draft is made here.
    #[tokio::test]
    async fn the_note_of_a_repository_form_that_is_gone_is_shown_as_the_form_shows_it() {
        use super::*;
        use crate::app::dashboard_forms::{Browser, text};
        use crate::pages::repositories::RepositoryForm;
        use dom_query::Document;
        let browser = Browser::new().await;
        let id = id("01M9SY6DNVZS8JAG15ZS5YMNRZ").unwrap();
        let ordinary = browser.get(&format!("/items/{id}")).await;
        let user = SignedIn {
            actor: "fixture-editor".into(),
            csrf: ordinary
                .select("input[name=csrf]")
                .attr("value")
                .unwrap()
                .to_string(),
        };
        for (note, escaped_text, shown) in [
            ("\nsecond line", false, "\nsecond line"),
            ("a\0b\\c", false, r"a\0b\\c"),
            (r"a\0b\\c", true, r"a\0b\\c"),
        ] {
            let draft = Draft {
                status: StatusCode::CONFLICT,
                reason: "item changed".into(),
                hash: Some(Hash::of(b"observed revision").to_string()),
                typed: Typed::Repository {
                    resource: Some("nosuch".into()),
                    form: RepositoryForm {
                        address: "https://example.org/team/plan.git".into(),
                        note: note.into(),
                        escaped_text,
                        ..RepositoryForm::default()
                    },
                },
            };
            let response = render_item(
                browser.state.clone(),
                user.clone(),
                id,
                ShowQuery::default(),
                StatusCode::CONFLICT,
                Some(draft),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), StatusCode::CONFLICT);
            let page = Document::from(text(response).await);
            assert!(
                page.select("#resources")
                    .text()
                    .contains("This resource is gone."),
                "{note:?}"
            );
            let area = page.select("#resources form[data-draft] textarea[name=note][readonly]");
            assert_eq!(area.length(), 1, "{note:?}");
            assert_eq!(area.text().as_ref(), shown, "{note:?}");
            assert_eq!(
                page.select("#resources form[data-draft] input[name=address]")
                    .attr("value")
                    .as_deref(),
                Some("https://example.org/team/plan.git")
            );
        }
    }

    #[tokio::test]
    async fn stage_query_keeps_the_child_items_fragment_on_the_actual_list() {
        let browser = crate::app::dashboard_forms::Browser::new().await;
        let page = browser
            .get("/items/01M9SY6DNVZS8JAG15ZS5YMNRZ?stage=k3f9qz")
            .await;
        let children = page.select("#child-items");
        assert_eq!(children.length(), 1);
        assert!(children.is("[data-child-items]"));
        assert!(
            children
                .select("a[href='/items/01M9SZEPVB79946KQNSEW3Y8Y4']")
                .exists()
        );
    }
}
