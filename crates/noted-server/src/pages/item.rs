//! The item pages: show, create, edit, move, delete (WP-32) and the resource routes (WP-52).
//!
//! Every form that changes an item carries the item's `hash`. The fields of the form structs
//! below belong to the work package that implements the handler.

use crate::pages::{
    activity,
    layout::{escape_nuls, lf},
    stages,
};
use crate::render::{MarkdownPage, RenderCtx, render_markdown};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect};
use maud::{Html, html};
use noted_core::{
    Expect, Hash, Index, Item, ItemId, Kind, Store,
    ops::{self, DeleteMode, OpError, Placement},
};

use axum::extract::{Path, Query, State};
use axum::response::Response;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::layout::{self, PageError};

/// The query of `GET /items/new`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewQuery {
    /// The id of the parent; absent or empty = a root item.
    #[serde(default)]
    pub parent: Option<String>,
    /// `note` (default) or `todo`.
    #[serde(default)]
    pub kind: Option<String>,
}

/// The form of `POST /items` and `POST /items/{id}`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ItemForm {
    /// Preview the body without saving.
    #[serde(default)]
    pub intent: String,
    /// Return an inline creation to its parent.
    #[serde(default)]
    pub child: bool,
    /// Edit only: the hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// Create only: the id of the parent.
    #[serde(default)]
    pub parent: Option<String>,
    /// Create only: `note` or `todo`.
    #[serde(default)]
    pub kind: Option<String>,
    /// Create only, todos: the workflow slug.
    #[serde(default)]
    pub workflow: Option<String>,
    /// The title.
    #[serde(default)]
    pub title: String,
    /// The tags, separated by spaces or commas.
    #[serde(default)]
    pub tags: String,
    /// Todos: the due date `YYYY-MM-DD`, or empty.
    #[serde(default)]
    pub due: String,
    /// The Markdown body.
    #[serde(default)]
    pub body: String,
    /// The textarea uses visible escapes for NUL and backslash.
    #[serde(default)]
    pub escaped_body: bool,
}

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
            Ok(page(false, layout::Tab::Tree, "Deleted item", &user, dashboard.clone(), StatusCode::CONFLICT, html! {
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
                    (rid, f.url.as_str(), change.hash.ok_or(PageError::NotFound)?)
                }
                ResourceAction::Archive(rid, _) => {
                    let r = item.resource(rid)
                        .ok_or_else(|| PageError::BadRequest("unknown resource".into()))?;
                    (rid.clone(), r.url.as_str(), current)
                }
            };
            let mut options = noted_archive::ArchiveOptions::from_config(&store.config()?.archive, host.allow_private);
            options.max_bytes = options.max_bytes.min(host.max_bytes.unwrap_or(noted_core::limits::ARCHIVE_MAX_BYTES));
            if !host.allow_private {
                options.command.clear();
            }
            let archived = noted_archive::archive_url_with(store, url, &options, fetcher.as_ref())?;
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
        Ok(page(false, layout::Tab::Tree, &item.title, &user, dashboard, issue.0, html!{
            p role="alert" { @if added {"link added; "} (issue.1) }
            h2 {"Submitted"} (submitted)
            h2 {"Current"} (detail(store, index, &item, hash, &user, None, None)?)
        }))
    }).await
}

fn resource_form(user: &SignedIn, id: ItemId, hash: Hash, draft: Option<&ResourceForm>) -> Html {
    html! {
        form data-unsaved[draft.is_some()] method="post" action={"/items/" (id) "/resources"} {
            (history_key(&hash.to_string()))
            (layout::version_fields(user, hash))
            (resource_inputs(draft.unwrap_or(&ResourceForm::default())))
            button { "Add link" }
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

fn id(raw: &str) -> Result<ItemId, PageError> {
    raw.parse().map_err(|_| PageError::NotFound)
}
fn load(store: &Store, id: ItemId) -> Result<(Item, Hash), PageError> {
    ops::load_item(store, &id).map_err(|e| match e {
        OpError::NotFound(_) => PageError::NotFound,
        e => e.into(),
    })
}
fn redirect(id: ItemId) -> Response {
    Redirect::to(&format!("/items/{id}")).into_response()
}

fn unavailable(error: &PageError) -> bool {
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
fn page(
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
struct Issue(StatusCode, String);
impl Issue {
    fn invalid(msg: impl ToString) -> Self {
        Self(StatusCode::UNPROCESSABLE_ENTITY, msg.to_string())
    }
    fn stale() -> Self {
        Self(
            StatusCode::CONFLICT,
            "This item or its tree changed since the page was loaded".into(),
        )
    }
    fn op(e: OpError) -> Result<Self, PageError> {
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
fn expected(raw: &Option<String>, current: Hash) -> Result<Hash, Issue> {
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
fn parent(raw: &str) -> Result<Option<ItemId>, Issue> {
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
fn parent_title<'a>(index: &'a Index, raw: &str) -> &'a str {
    if raw.is_empty() {
        return "Root";
    }
    raw.parse()
        .ok()
        .and_then(|id| index.get(&id))
        .map_or("Unavailable item", |entry| entry.title.as_str())
}
fn parent_select(index: &Index, selected: &str, exclude: Option<ItemId>) -> Html {
    let selected_id = selected.parse().ok();
    let mut pending: Vec<_> = index
        .roots()
        .iter()
        .chain(index.lost())
        .rev()
        .map(|id| (id, 0usize))
        .collect();
    let mut entries = Vec::new();
    while let Some((id, depth)) = pending.pop() {
        if Some(*id) == exclude {
            continue;
        }
        if let Some(entry) = index.get(id) {
            entries.push((entry, depth));
        }
        pending.extend(index.children(id).iter().rev().map(|id| (id, depth + 1)));
    }
    html! {
        select name="parent" {
            option value="" selected[selected.is_empty()] { "Root" }
            @if !selected.is_empty() && !entries.iter().any(|(entry,_)| Some(entry.id) == selected_id) {
                option selected value=(selected) { "Unavailable parent" }
            }
            @for (entry,depth) in entries {
                option value=(entry.id) selected[Some(entry.id) == selected_id] { ("— ".repeat(depth.min(16))) (&entry.title) }
            }
        }
    }
}

fn move_controls(index: &Index, item: &Item, hash: Hash, user: &SignedIn) -> Html {
    let path = format!("/items/{}", item.id);
    let destination = item.parent.map(|id| id.to_string()).unwrap_or_default();
    html! {
            details.item-actions id="move-item" data-protect-open { summary { "Move" }
            a href={"/tree/" (item.id)} { "Browse subtree" }
            @for (action, peer) in ["up", "down"].into_iter().zip(peers(index, item)) {
                @if let Some(peer) = peer {
                    form data-protect-focus method="post" action={(path) "/move"} {
                        (layout::version_fields(user, hash))
                        input type="hidden" name="neighbour" value=(peer);
                        input type="hidden" name="parent" value=(item.parent.map(|p| p.to_string()).unwrap_or_default());
                        button name="action" value=(action) { "Move " (action) }
                    }
                }
            }
            form data-protect-focus method="post" action={(path) "/move"} {
                (history_key(&hash.to_string()))
                (layout::version_fields(user, hash))
                label { "New parent" (parent_select(index, &destination, Some(item.id))) }
                button name="action" value="to" { "Move" }
            }
            }
    }
}

fn delete_controls(index: &Index, item: &Item, hash: Hash, user: &SignedIn) -> Html {
    html! {
        section.item-actions data-item-actions { details id="delete-item" data-protect-open { summary { "Delete" }
            @for (name, mode, caption) in [("subtree", DeleteMode::Subtree, "Delete subtree"), ("reparent", DeleteMode::Reparent, "Delete and reparent children")] {
                @let ids = affected(index, item.id, mode);
                section { h3 { (caption) }
                    p { "Affected items:" } (links(index, &ids))
                    form method="post" action={"/items/" (item.id) "/delete"} {
                        (layout::version_fields(user, hash))
                        input type="hidden" name="versions" value=(digest(index, &ids));
                        button.danger name="mode" value=(name) { "Confirm: " (caption) }
                    }
                }
            }
        } }
    }
}
fn resources(
    store: &Store,
    item: &Item,
    hash: Hash,
    user: &SignedIn,
    markdown: &MarkdownPage<'_>,
) -> Result<Html, PageError> {
    let mut descriptions = BTreeMap::new();
    for hash in item.resources.iter().filter_map(|r| r.archive) {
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
    Ok(html! {
        section.card {
            h2 { "Resources" }
            ul.resources data-resource-list { @for (i, r) in item.resources.iter().enumerate() {
                li.card id={"resource-" (&r.id)} {
                    @if let Ok(url) = url::Url::parse(&r.url) && matches!(url.scheme(), "http" | "https") {
                        a href=(url.as_str()) { (r.title.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(&r.url)) }
                        p.resource-meta { (url.host_str().unwrap_or_default()) }
                    } @else { (&r.url) }
                    @if let Some(note) = &r.note { div.markdown {
                        (Html::from_already_escaped(markdown.render(note, Some(&format!("resource:{i}")))))
                    } }
                    @if let Some(archive) = r.archive { p {
                        a href={"/blobs/" (archive)} { "Archived copy" }
                        @if let Some(at) = r.archived_at { " · " (layout::timestamp(at)) }
                        @if let Some(Some(meta)) = descriptions.get(&archive) { " · " (meta.size) " bytes · " (&meta.media_type) }
                        @else { " · archive description unavailable" }
                    } }
                    @else { p.resource-meta { "Not archived" } form method="post" action={"/items/" (item.id) "/resources/" (&r.id) "/archive"} {
                        (layout::version_fields(user, hash)) button.btn.secondary.small { "Archive" }
                    } }
                    a href={"/items/" (item.id) "/resources/" (&r.id) "/note"} { "Edit note" }
                }
            } }
            details data-protect-open { summary { "Add link" } (resource_form(user,item.id,hash,None)) }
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

fn label_controls(
    index: &Index,
    item: &Item,
    hash: Hash,
    user: &SignedIn,
    defs: &BTreeMap<String, noted_core::LabelDef>,
) -> Html {
    let names: BTreeSet<_> = index
        .labels()
        .into_iter()
        .map(|label| label.name)
        .chain(defs.keys().cloned())
        .collect();
    let path = format!("/items/{}/labels", item.id);
    html! {
        @for name in &item.tags { form method="post" action=(&path) {
            (layout::version_fields(user, hash)) (layout::linked_label(name, defs.get(name)))
            button.secondary.small name="remove" value=(name) aria-label={"Remove " (name)} { "Remove" }
        } }
        details data-protect-open { summary { "Add label" } form method="post" action=(path) {
            (history_key(&hash.to_string()))
            (layout::version_fields(user, hash))
            label { "Label" input required name="add" list="label-names"; }
            datalist id="label-names" { @for name in names { option value=(name) {} } }
            button.secondary { "Add label" }
        } }
    }
}
fn detail(
    store: &Store,
    index: &Index,
    item: &Item,
    hash: Hash,
    user: &SignedIn,
    show: Option<&ShowQuery>,
    label_form: Option<Html>,
) -> Result<Html, PageError> {
    let workflows = WorkflowOptions::load(store)?;
    let defs = &workflows.config.labels;
    let today = layout::today();
    let ctx = RenderCtx {
        budget: &std::cell::RefCell::new(crate::render::page_budget()),
        index,
        resources: &item.resources,
    };
    let page = MarkdownPage::new(ctx);
    let markdown = page.render(&item.body, None);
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
    Ok(html! {
        article.item-content data-item=(item.id) {
            header.item-heading data-item-heading {
                (layout::breadcrumb(index,&item.id,&item.title))
                @if show.is_some() { h1 { (&item.title) } }
                div.item-toolbar {
                    (layout::kind_glyph(item.kind))
                    @if let Some(state) = index.get(&item.id).and_then(layout::work_state) { (layout::state_badge(state)) }
                    (layout::labels(&item.tags, defs))
                }
            }
            div.item-columns {
                div.item-main {
                    section.markdown.card data-item-body aria-label="Description" { @if markdown.trim().is_empty() { p { "No description yet" } } (Html::from_already_escaped(markdown))
                        a.btn.secondary href={"/items/" (item.id) "/edit"} { "Edit" }
                    }
                    @if item.todo.is_some() { div.item-stages.card { (stages::stage_controls(user,item,hash,show.and_then(|q| q.stage.as_deref()), &ctx)) } }
                    section.children.card { div id="child-items" data-child-items { h2 { "Child items · " (children.len()) }
                        @let subtree = index.rollup(&item.id);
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
                    section.card data-linked-items { h2 { "Linked items" } h3 { "Links from this item" } (links(index,index.links(&item.id)))
                        div.backlinks { h3 { "Backlinks" } (links(index,index.backlinks(&item.id))) }
                    }
                    (resources(store,item,hash,user,&page)?)
                    (activity(store,item,index,defs)?)
                }
                aside.attributes.card id="attributes" { h2 { "Attributes" } dl.values data-item-values {
                    @if let Some(todo) = &item.todo { dt { "State" } dd {
                        @if let Some(state) = index.get(&item.id).and_then(layout::work_state) { (layout::state_badge(state)) }
                        form data-state-form method="post" action=(format!("/items/{}/state", item.id)) {
                            (layout::version_fields(user,hash))
                            @if todo.state == noted_core::TodoState::Cancelled { button.btn.secondary name="action" value="reopen" { "Reopen" } }
                            @else { button.btn.secondary name="action" value="cancel" { "Cancel todo" } }
                        }
                    } }
                    dt { "Labels" } dd { (label_controls(index,item,hash,user,defs)) }
                    @if let Some(todo) = &item.todo { dt { "Due date" } dd {
                        @if todo.due.is_some() { (layout::due_date(todo.due,today)) } @else { "None" }
                        details data-protect-open { summary { "Edit due date" }
                            (due_form(user, item.id, &hash.to_string(), &todo.due.map(|d|d.to_string()).unwrap_or_default(), None))
                        }
                    } dt { "Workflow" } dd { (workflow_name) } }
                    dt { "Parent" } dd { @if let Some(p) = item.parent.and_then(|p| index.get(&p)) { (layout::item_ref(index,p)) } @else { "Root" } (move_controls(index,item,hash,user)) }
                    dt { "Created" } dd { (layout::timestamp(item.created)) } dt { "Last change" } dd { (layout::timestamp(item.updated)) }
                }
                    @if let Some(form) = label_form { (form) }
                    (delete_controls(index,item,hash,user)) }
            }
        }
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

/// Renders the current item, optionally with a caller's submitted label form and refusal.
pub(super) async fn render_item(
    state: AppState,
    user: SignedIn,
    id: ItemId,
    query: ShowQuery,
    status: StatusCode,
    label_form: Option<Html>,
) -> Result<Response, PageError> {
    let dashboard = state.dashboard();
    state
        .blocking(move |store, index| {
            let (item, hash) = match (load(store, id), label_form.as_ref()) {
                (Err(e), Some(draft)) if !matches!(e, PageError::NotFound) && unavailable(&e) => {
                    return Ok(page(
                        false,
                        layout::Tab::Tree,
                        "Item unavailable",
                        &user,
                        dashboard,
                        status,
                        html! {
                            p { "The item no longer exists or cannot be read." }
                            (draft) a href="/tree" { "Back to tree" }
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
                        tab: Some(layout::Tab::Tree),
                        user: Some(&user),
                        store: dashboard,
                    },
                    detail(store, index, &item, hash, &user, Some(&query), label_form)?,
                ),
            )
                .into_response())
        })
        .await
}

fn edit_values(item: &Item, hash: Hash) -> ItemForm {
    let escaped_body = item.body.contains('\0');
    ItemForm {
        title: item.title.clone(),
        body: if escaped_body {
            escape_nuls(&item.body)
        } else {
            item.body.clone()
        },
        escaped_body,
        tags: item.tags.join(", "),
        due: item
            .todo
            .as_ref()
            .and_then(|t| t.due)
            .map(|d| d.to_string())
            .unwrap_or_default(),
        hash: Some(hash.to_string()),
        ..Default::default()
    }
}
fn draft_fields(form: &ItemForm, show_due: bool) -> Html {
    html! {
        label { "Title" input name="title" value=(&form.title) required; }
        label { "Labels" input name="tags" value=(&form.tags); }
        @if show_due || !form.due.is_empty() {
            label { "Due date" input type="date" name="due" value=(&form.due); }
            @if !form.due.is_empty() && form.due.parse::<jiff::civil::Date>().is_err() { p.errors { "Submitted date: " (&form.due) } }
        }
        @if form.escaped_body || form.body.contains('\0') { input type="hidden" name="escaped_body" value="true"; span { (r"Use \0 for NUL and \\ for a backslash.") } }
    }
}

fn field_text(value: &str, escaped: bool) -> (String, bool) {
    if escaped {
        (value.replace('\0', r"\0"), true)
    } else if value.contains('\0') {
        (escape_nuls(value), true)
    } else {
        (value.to_owned(), false)
    }
}

// Chromium restores edited controls by form action and leading control names on Back.
// Give each revision a distinct form signature so an old draft cannot acquire a new hash.
fn history_key(version: &str) -> Html {
    html! { input hidden readonly type="text" name={"revision-" (version)} value=""; }
}

struct WorkflowOptions {
    templates: Vec<(String, noted_core::Workflow)>,
    config: noted_core::config::StoreConfig,
}
impl WorkflowOptions {
    fn load(store: &Store) -> Result<Self, PageError> {
        Ok(Self {
            templates: ops::list_workflows(store)?,
            config: store.config()?,
        })
    }
    fn select(&self, selected: Option<&str>) -> Html {
        let value = selected.unwrap_or("");
        let default_slug = self.config.todo.default_workflow.as_str();
        let default = self
            .templates
            .iter()
            .find(|(slug, _)| slug == default_slug)
            .map_or(default_slug, |(_, w)| w.name.as_str());
        html! { label { "Workflow" select name="workflow" { option value="" selected[value.is_empty()] { "Default (" (default) ")" }
            @for (slug,w) in &self.templates { option value=(slug) selected[slug==value] { (&w.name) } }
            @if !value.is_empty() && !self.templates.iter().any(|(slug,_)|slug==value) { option value=(value) selected { (value) } }
        } } }
    }
}
fn editor(
    form: &ItemForm,
    current: Option<(&Item, Hash)>,
    user: &SignedIn,
    index: &Index,
    workflows: Option<&WorkflowOptions>,
    issue: Option<&Issue>,
) -> Html {
    let target = current.map_or_else(|| "/items".into(), |(i, _)| format!("/items/{}", i.id));
    let kind = form.kind.as_deref().unwrap_or("note");
    let parent = form.parent.as_deref().unwrap_or("");
    let cancel = current
        .map(|(i, _)| i.id)
        .or_else(|| parent.parse().ok())
        .map_or_else(|| "/tree".to_string(), |id| format!("/items/{id}"));
    let todo = current.map_or(kind == "todo", |(i, _)| i.kind == Kind::Todo);
    let version = current.map(|(_, hash)| {
        if issue.is_some_and(|i| i.0 == StatusCode::CONFLICT) {
            hash.to_string()
        } else {
            form.hash.clone().unwrap_or_default()
        }
    });
    html! {
        @if let Some(issue) = issue {
            p role="alert" { (&issue.1) }
            @if issue.0 == StatusCode::CONFLICT && let Some((item, _)) = current {
                (current_version(item, html! {}))
                h2 { "Submitted draft" }
            }
        }
        form.item-editor.card data-draft data-unsaved[issue.is_some() || !form.intent.is_empty()] action=(target) method="post" {
            (layout::csrf_field(user))
            @if let Some(version) = version { (history_key(&version)) input type="hidden" name="hash" value=(version); }
            @else {
                label { "Kind" select name="kind" {
                    @for (value,label) in [("note", "Note"), ("todo", "Todo")] { option selected[kind == value] value=(value) { (label) } }
                    @if !matches!(kind, "note" | "todo") { option selected value=(kind) { (kind) } }
                } }
                label { "Parent" (parent_select(index, parent, None)) }
                @if let Some(options) = workflows && (kind == "todo" || form.workflow.as_deref().is_some_and(|v| !v.is_empty())) { (options.select(form.workflow.as_deref())) }

                @if form.child { input type="hidden" name="child" value="true"; }
            }
            (draft_fields(form, todo))
            (layout::editor_field(&layout::EditorField { name:"body", label:"Markdown body", value:&field_text(&form.body,form.escaped_body).0, rows:16, preview:true, item:current.map(|(i,_)| &i.id) }))
            div.editor-buttons {
                button type="submit" { @if issue.is_some_and(|i| i.0 == StatusCode::CONFLICT) { "Apply to current version" } @else { "Save" } }
                @if current.is_none() { button.secondary data-kind-options type="submit" name="intent" value="configure" formnovalidate { "Update kind options" } }
                span.editor-secondary { button.secondary type="submit" name="intent" value="preview" formnovalidate { "Preview" }
                a.btn.secondary data-cancel href=(cancel) { "Cancel" }
                }
            }
        }
        @if form.intent == "preview" && let Ok(body) = submitted_body(form) { section.card.markdown { h2 { "Preview" }
            (Html::from_already_escaped(render_markdown(&body, &RenderCtx{budget:&std::cell::RefCell::new(crate::render::page_budget()),index,resources:current.map_or(&[],|(item,_)|item.resources.as_slice())})))
        } }
    }
}
/// Display a new item form.
pub async fn new_form(
    State(state): State<AppState>,
    user: SignedIn,
    Query(q): Query<NewQuery>,
) -> Result<Response, PageError> {
    let index = state.index().await?;
    let workflows = state.blocking(|s, _| WorkflowOptions::load(s)).await?;
    let form = ItemForm {
        parent: q.parent,
        kind: q.kind,
        ..Default::default()
    };
    Ok(page(
        true,
        layout::Tab::Add,
        "New item",
        &user,
        state.dashboard(),
        StatusCode::OK,
        editor(&form, None, &user, &index, Some(&workflows), None),
    ))
}
/// Display the edit form for the current version.
pub async fn edit_form(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let (item, hash) = state.blocking(move |s, _| load(s, id)).await?;
    Ok(page(
        true,
        layout::Tab::Tree,
        "Edit item",
        &user,
        state.dashboard(),
        StatusCode::OK,
        editor(
            &edit_values(&item, hash),
            Some((&item, hash)),
            &user,
            &*state.index().await?,
            None,
            None,
        ),
    ))
}
fn tags(s: &str) -> Vec<String> {
    s.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}
fn submitted_body(form: &ItemForm) -> Result<String, Issue> {
    layout::submitted_text(&form.body, form.escaped_body).map_err(Issue::invalid)
}
fn parse_due(raw: &str) -> Result<jiff::civil::Date, Issue> {
    raw.parse()
        .map_err(|_| Issue::invalid(format!("due date: {raw} is not a date (use YYYY-MM-DD)")))
}

fn due_form(user: &SignedIn, id: ItemId, version: &str, due: &str, issue: Option<&Issue>) -> Html {
    html! {
        form method="post" action={"/items/" (id)} data-unsaved[issue.is_some()] {
            (history_key(version)) (layout::csrf_field(user)) input type="hidden" name="hash" value=(version);
            input type="hidden" name="intent" value="due";
            label { "Due date" input type="date" name="due" value=(due); }
            @if !due.is_empty() && parse_due(due).is_err() { p.errors { "Submitted date: " (due) } }
            button { @if issue.is_some_and(|i| i.0 == StatusCode::CONFLICT) { "Apply to current version" } @else { "Save" } }
            a.btn.secondary href={"/items/" (id)} { "Cancel" }
        }
    }
}
fn new_item(form: &ItemForm) -> Result<ops::NewItem, Issue> {
    if form.kind.as_deref().unwrap_or("note") == "note"
        && (!form.due.is_empty() || form.workflow.as_deref().is_some_and(|s| !s.is_empty()))
    {
        return Err(Issue::invalid("only a todo has a due date or workflow"));
    }
    Ok(ops::NewItem {
        title: form.title.clone(),
        tags: tags(&form.tags),
        body: submitted_body(form)?,
        kind: match form.kind.as_deref().unwrap_or("note") {
            "note" => Kind::Note,
            "todo" => Kind::Todo,
            _ => return Err(Issue::invalid("invalid kind")),
        },
        place: Placement::Last(parent(form.parent.as_deref().unwrap_or(""))?),
        workflow: form.workflow.clone().filter(|s| !s.is_empty()),
        due: if form.due.is_empty() {
            None
        } else {
            Some(parse_due(&form.due)?)
        },
    })
}
/// Create an item and redirect to its page.
pub async fn create(
    State(state): State<AppState>,
    user: SignedIn,
    CsrfForm(form): CsrfForm<ItemForm>,
) -> Result<Response, PageError> {
    let dashboard = state.dashboard();
    state
        .blocking(move |s, index| {
            if matches!(form.intent.as_str(), "preview" | "configure") {
                let issue = submitted_body(&form).err();
                return Ok(page(
                    true,
                    layout::Tab::Add,
                    "New item",
                    &user,
                    dashboard,
                    issue.as_ref().map_or(StatusCode::OK, |i| i.0),
                    editor(
                        &form,
                        None,
                        &user,
                        index,
                        Some(&WorkflowOptions::load(s)?),
                        issue.as_ref(),
                    ),
                ));
            }
            let issue = match new_item(&form) {
                Ok(new) => match ops::create_item(s, index, new, &user.actor) {
                    Ok((id, _)) => {
                        return Ok(redirect(if form.child {
                            form.parent
                                .as_deref()
                                .and_then(|p| p.parse().ok())
                                .unwrap_or(id)
                        } else {
                            id
                        }));
                    }
                    Err(e) => Issue::op(e)?,
                },
                Err(e) => e,
            };
            Ok(page(
                true,
                layout::Tab::Add,
                "New item",
                &user,
                dashboard,
                issue.0,
                editor(
                    &form,
                    None,
                    &user,
                    index,
                    Some(&WorkflowOptions::load(s)?),
                    Some(&issue),
                ),
            ))
        })
        .await
}
fn patch(form: &ItemForm, item: &Item) -> Result<ops::ItemPatch, Issue> {
    if form.intent == "due" {
        if item.todo.is_none() {
            return Err(Issue::invalid("only a todo has a due date"));
        }
        let date = if form.due.is_empty() {
            None
        } else {
            Some(parse_due(&form.due)?)
        };
        return Ok(ops::ItemPatch {
            due: Some(date),
            ..Default::default()
        });
    }
    let body = submitted_body(form)?;
    Ok(ops::ItemPatch {
        title: Some(form.title.clone()),
        tags: (form.tags != item.tags.join(", ")).then(|| tags(&form.tags)),
        body: (lf(&item.body) != body).then_some(body),
        due: if form.due.is_empty() {
            (item.kind == Kind::Todo).then_some(None)
        } else {
            Some(Some(parse_due(&form.due)?))
        },
    })
}
fn save_edit(
    s: &Store,
    index: &Index,
    id: ItemId,
    form: &ItemForm,
    user: &SignedIn,
    dashboard: layout::Dashboard,
) -> Result<Response, PageError> {
    let (item, hash) = load(s, id)?;
    if form.intent == "preview" {
        let issue = submitted_body(form).err();
        return Ok(page(
            true,
            layout::Tab::Tree,
            "Edit item",
            user,
            dashboard,
            issue.as_ref().map_or(StatusCode::OK, |i| i.0),
            editor(form, Some((&item, hash)), user, index, None, issue.as_ref()),
        ));
    }
    let attribute_draft;
    let form = if form.intent == "attributes" {
        attribute_draft = ItemForm {
            tags: form.tags.clone(),
            due: form.due.clone(),
            hash: form.hash.clone(),
            ..edit_values(&item, hash)
        };
        &attribute_draft
    } else {
        form
    };
    let issue = match expected(&form.hash, hash).and_then(|h| Ok((h, patch(form, &item)?))) {
        Ok((hash, patch)) => {
            match ops::update_item(s, &id, patch, Expect::Hash(hash), &user.actor) {
                Ok(_) => return Ok(redirect(id)),
                Err(e) => Issue::op(e)?,
            }
        }
        Err(e) => e,
    };
    let (item, hash) = load(s, id)?;
    if form.intent == "due" {
        let version = if issue.0 == StatusCode::CONFLICT {
            hash.to_string()
        } else {
            form.hash.clone().unwrap_or_default()
        };
        return Ok(page(
            false,
            layout::Tab::Tree,
            &item.title,
            user,
            dashboard,
            issue.0,
            html! {
                p.errors role="alert" { (&issue.1) }
                @if issue.0 == StatusCode::CONFLICT { (current_version(&item, html! {})) }
                (due_form(user,id,&version,&form.due,Some(&issue)))
            },
        ));
    }
    Ok(page(
        true,
        layout::Tab::Tree,
        "Edit item",
        user,
        dashboard,
        issue.0,
        editor(form, Some((&item, hash)), user, index, None, Some(&issue)),
    ))
}

/// Save an edit with its original version precondition.
pub async fn update(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    CsrfForm(form): CsrfForm<ItemForm>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |s, index| {
            match save_edit(s,index, id, &form, &user, dashboard.clone()) {
                Err(e) if unavailable(&e) && form.hash.as_deref().is_some_and(|h| h.parse::<Hash>().is_ok()) => {
                    Ok(page(false, layout::Tab::Tree, "Edit item", &user, dashboard, StatusCode::CONFLICT, html! {
                        p role="alert" { "This item no longer exists or cannot be read. Copy your draft below to recover it." }
                        a.btn.secondary href="/tree" { "Back to tree" }
                        fieldset { legend { "Submitted draft" }
                            input type="hidden" name="hash" value=[form.hash.as_deref()];
                            (draft_fields(&form, true))
                            label { "Markdown body" textarea readonly name="body" rows="16" { "\n" (field_text(&form.body,form.escaped_body).0) } }
                        }
                    }))
                }
                result => result,
            }
        })
        .await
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
fn current_version(item: &Item, attributes: Html) -> Html {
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
            Ok((hash, place)) => {
                match ops::move_item(s, index, &id, place, Expect::Hash(hash), &user.actor) {
                    Ok(_) => return Ok(redirect(id)),
                    Err(e) => Issue::op(e)?,
                }
            }
            Err(e) => e,
        };
    let (item, hash) = load(s, id)?;
    let current = html! { dt { "Parent" } dd { (parent_title(index, &item.parent.map(|p| p.to_string()).unwrap_or_default())) } };
    let draft = html! { form.card data-unsaved method="post" action={"/items/" (id) "/move"} {
        (history_key(&hash.to_string()))
        (layout::version_fields(user, hash)) p { "Submitted move: " (&form.action) @if !form.neighbour.is_empty() { " " (parent_title(index,&form.neighbour)) } }
        input type="hidden" name="neighbour" value=(&form.neighbour);
        label { "Destination parent" (parent_select(index, &form.parent, Some(id))) }
        button name="action" value=(&form.action) { @if issue.0 == StatusCode::CONFLICT { "Apply to current version" } @else { "Move" } }
    } };
    Ok(page(
        false,
        layout::Tab::Tree,
        &item.title,
        user,
        dashboard,
        issue.0,
        action_error(&issue, &item, current, draft),
    ))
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
                        layout::Tab::Tree,
                        "Move item",
                        &user,
                        dashboard,
                        StatusCode::CONFLICT,
                        html! {
                            p role="alert" { "This item no longer exists or cannot be read. The move was not saved." }
                            h2 { "Submitted move" }
                            input type="hidden" name="hash" value=[form.hash.as_deref()];
                            a.btn.secondary href="/tree" { "Back to tree" }
                            p { "Action: " (form.action) }
                            label { "Destination parent" (parent_select(index, &form.parent, Some(id))) }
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
                    Ok(_) => return Ok(Redirect::to("/tree").into_response()),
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
            Ok(page(false, layout::Tab::Tree,&item.title,&user,dashboard,issue.0,action_error(&issue,&item,html!{},draft)))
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
        layout::Tab::Tree,
        title,
        user,
        dashboard,
        status,
        html! {
            section.card {
                @if let Some(resource) = resource { h2 { (resource.title.as_ref().unwrap_or(&resource.url)) } }
                @else { p { "The current item or resource is unavailable" } }
                @if let Some((_, issue)) = rejected { p.errors role="alert" { (&issue.1) } }
                form.item-editor data-draft data-unsaved[rejected.is_some()] method="post" action={"/items/" (id) "/resources/" (rid) "/note"} {
                    (layout::csrf_field(user))
                    @if let Some(version) = version { (history_key(&version)) input type="hidden" name="hash" value=(version); }
                    @if escaped { input type="hidden" name="escaped_text" value="true"; span { (r"Use \0 for NUL and \\ for a backslash.") } }
                    (layout::editor_field(&layout::EditorField {name:"text", value:&text, label:"Resource note", preview:true, item:Some(&id), rows:8}))
                    div.editor-buttons { button disabled[resource.is_none()] { @if status == StatusCode::CONFLICT { "Apply to current version" } @else { "Save" } }
                        a.btn.secondary data-cancel href=(back) { "Cancel" } }
                }
                @if status == StatusCode::CONFLICT && resource.is_some() { h2 { "Current text" } pre { "\n" (field_text(note, false).0) } }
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
        let current = ordinary.select("input[name=hash]").attr("value").unwrap();
        assert_ne!(current.as_ref(), submitted.to_string());
        for (status, reason) in [
            (StatusCode::CONFLICT, "item changed"),
            (StatusCode::UNPROCESSABLE_ENTITY, "invalid label"),
        ] {
            let slot = html! { form method="post" action={"/items/" (id) "/labels"} data-unsaved {
                p role="alert" { (reason) } (layout::version_fields(&user, submitted))
                input name="add" value="typed & kept"; input name="remove" value="other";
            } };
            let response = render_item(
                browser.state.clone(),
                user.clone(),
                id,
                ShowQuery::default(),
                status,
                Some(slot),
            )
            .await
            .unwrap();
            assert_eq!(response.status(), status);
            let page = Document::from(text(response).await);
            let draft = page.select("aside form[data-unsaved]");
            assert_eq!(draft.select("[role=alert]").text().as_ref(), reason);
            for (key, value) in [
                ("add", "typed & kept"),
                ("remove", "other"),
                ("hash", submitted.to_string().as_str()),
                ("csrf", &user.csrf),
            ] {
                assert_eq!(
                    draft
                        .select(&format!("input[name={key}]"))
                        .attr("value")
                        .as_deref(),
                    Some(value)
                );
            }
            assert_eq!(
                page.select("form[data-state-form] input[name=hash]")
                    .attr("value")
                    .as_ref(),
                Some(&current)
            );
            for selector in [
                "main h1",
                "[data-item-body]",
                "#child-items",
                "[data-item-values]",
            ] {
                assert!(ordinary.select(selector).exists());
                assert_eq!(
                    page.select(selector).html(),
                    ordinary.select(selector).html()
                );
            }
            assert!(!ordinary.select("form[data-unsaved]").exists());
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
