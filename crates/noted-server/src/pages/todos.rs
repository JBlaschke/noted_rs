//! The old todo list address, which redirects to the Items page (D40), and the filter fields
//! and card summaries that the Board uses.

use axum::extract::{Query, State};
use axum::response::Response;
use maud::{Html, html};
use noted_core::{
    Entry, Index, ItemFilter, ItemSort, ItemState, TodoFilter, WorkState, config::StoreConfig,
};
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::{self, PageError};

/// The query of `GET /todos`. Unknown values fall back to the defaults.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct TodosQuery {
    /// `active`, `blocked`, `open` (default), `done`, `cancelled` or `all`.
    #[serde(default)]
    pub view: Option<String>,
    /// Only todos with this tag.
    #[serde(default)]
    pub tag: Option<String>,
    /// Only todos made from this workflow.
    #[serde(default)]
    pub workflow: Option<String>,
    /// Only todos whose title contains this text.
    #[serde(default)]
    pub q: Option<String>,
    /// `due` (default), `updated` or `tree`.
    #[serde(default)]
    pub sort: Option<String>,
}

/// `GET /todos?view&tag&workflow&q&sort` redirects to the Items address of the same todos
/// (`kind=todo`, `state` from `view`, `label` from `tag`).
pub async fn list(
    State(_): State<AppState>,
    _user: SignedIn,
    Query(query): Query<TodosQuery>,
) -> Result<Response, PageError> {
    let state = query
        .view
        .as_deref()
        .and_then(ItemState::parse)
        .unwrap_or(ItemState::Open);
    let sort = match query.sort.as_deref().and_then(ItemSort::parse) {
        Some(sort @ (ItemSort::Due | ItemSort::Updated | ItemSort::Tree)) => sort,
        _ => ItemSort::Due,
    };
    let mut pairs = url::form_urlencoded::Serializer::new(String::new());
    pairs
        .append_pair("kind", "todo")
        .append_pair("state", state.as_str());
    for (key, value) in [
        ("label", &query.tag),
        ("workflow", &query.workflow),
        ("q", &query.q),
    ] {
        if let Some(value) = value.as_deref().filter(|v| !v.is_empty()) {
            pairs.append_pair(key, value);
        }
    }
    pairs.append_pair("sort", sort.as_str());
    // The filter drops what an address of Items would drop, and writes the canonical order.
    let filter = ItemFilter::from_query(&pairs.finish());
    Ok(super::tree::found(&format!("/items?{}", filter.to_query())))
}

pub(super) fn filter_fields(index: &Index, filter: &TodoFilter) -> Html {
    let mut tags = std::collections::BTreeSet::new();
    let mut workflows = std::collections::BTreeSet::new();
    for entry in index.entries() {
        if let Some(todo) = &entry.todo {
            tags.extend(&entry.tags);
            workflows.extend(&todo.workflow);
        }
    }
    html! {
        @for (name,label,options,selected) in [("tag","Label",tags,&filter.tag),("workflow","Workflow",workflows,&filter.workflow)] {
            label { (label) select data-autosubmit name=(name) {
                option value="" selected[selected.is_none()] { "Any" }
                @for value in options { option value=(value) selected[selected.as_ref()==Some(value)] { (value) } }
            } }
        }
        label { "Title" input name="q" value=[filter.text.as_deref()]; }
    }
}

pub(super) fn summary(
    index: &Index,
    entry: &Entry,
    config: &StoreConfig,
    column: Option<&str>,
    board: bool,
) -> Html {
    let Some(todo) = &entry.todo else {
        return html! {};
    };
    let children = index.children(&entry.id);
    html! {
        h2 { @if !board { (layout::kind_glyph(entry.kind)) " " } a href={"/items/" (entry.id)} { (&entry.title) } }
        div.todo-meta {
            @if let Some(state) = layout::work_state(entry) && (!board || state != WorkState::NotStarted) { (layout::state_badge(state)) }
            (layout::progress(entry.progress))
            @if !todo.waits_for.is_empty() { span { "waiting for " (todo.waits_for.join(", ")) } }
            @else if let Some(stage) = &todo.current_stage { span { (stage) } }
        }
        div.todo-meta {
            @if let Some(parent) = entry.parent.and_then(|id|index.get(&id)) { a href={"/items/" (parent.id)} { (&parent.title) } }
            (layout::due_date(todo.due,layout::today()))
            @if !children.is_empty() {
                @let subtree = index.rollup(&entry.id);
                span { (children.len()) (if children.len() == 1 { " child" } else { " children" }) " · subtree " (subtree.done) "/" (subtree.total) }
            }
            @for label in &entry.tags {
                @if Some(label.as_str()) != column { (layout::linked_label(label,config.labels.get(label))) }
            }
        }
    }
}
