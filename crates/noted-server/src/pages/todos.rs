//! The todo list and its filters and card summaries.

use axum::extract::{OriginalUri, Query, State};
use axum::response::{IntoResponse, Response};
use maud::{Html, html};
use noted_core::{Entry, Index, TodoFilter, TodoSort, TodoState, TodoView};
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::{self, Layout, PageError, Tab};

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

/// Lists filtered todos with controls that work without a script.
pub async fn list(
    State(state): State<AppState>,
    user: SignedIn,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<TodosQuery>,
) -> Result<Response, PageError> {
    let views = [
        (TodoView::Open, "Open"),
        (TodoView::Active, "Active"),
        (TodoView::Blocked, "Blocked"),
        (TodoView::Done, "Done"),
        (TodoView::Cancelled, "Cancelled"),
        (TodoView::All, "All"),
    ];
    let sorts = [TodoSort::Due, TodoSort::Updated, TodoSort::Tree];
    let filter = TodoFilter {
        view: views
            .into_iter()
            .map(|(view, _)| view)
            .find(|v| Some(v.as_str()) == query.view.as_deref())
            .unwrap_or_default(),
        sort: sorts
            .into_iter()
            .find(|v| Some(v.as_str()) == query.sort.as_deref())
            .unwrap_or_default(),
        tag: query.tag.filter(|s| !s.is_empty()),
        workflow: query.workflow.filter(|s| !s.is_empty()),
        text: query.q.filter(|s| !s.is_empty()),
    };
    let index = state.index().await?;
    let controls = html! {
        nav.filters aria-label="Todo views" { @for (view, label) in views {
            @let count = index.todos(&TodoFilter { view, ..filter.clone() }).len();
            @let mut query = url::form_urlencoded::Serializer::new(String::new());
            @let params = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).filter(|(key,_)| key != "view");
            @let href = format!("/todos?{}",query.extend_pairs(params).append_pair("view",view.as_str()).finish());
            (layout::filter_pill(&href, &format!("{label} {count}"), view == filter.view))
        } }
        form action="/todos" method="get" {
            input type="hidden" name="view" value=(filter.view.as_str());
            (filter_fields(&index,&filter))
            label { "Sort" select data-autosubmit name="sort" {
                @for (v,label) in sorts.into_iter().zip(["Due date","Last change","Tree order"]) { option value=(v.as_str()) selected[v == filter.sort] { (label) } }
            } }
            button { "Filter" }
        }
    };
    let frame = Layout {
        // v1.1 adapter: WP-110a replaces this body.
        editor: false,
        title: "Todos",
        user: Some(&user),
        tab: Some(Tab::Todos),
        store: state.dashboard(),
    };
    let content = html! {
        div data-live="todos" { (controls)
            @for entry in index.todos(&filter).iter().filter_map(|id|index.get(id)) {
                (overview(&index,entry,&user,&uri.to_string(),false))
            }
        }
    };
    Ok(layout::page(&frame, content).into_response())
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
        @for (name,label,options,selected) in [("tag","Tag",tags,&filter.tag),("workflow","Workflow",workflows,&filter.workflow)] {
            label { (label) select data-autosubmit name=(name) {
                option value="" selected[selected.is_none()] { "Any" }
                @for value in options { option value=(value) selected[selected.as_ref()==Some(value)] { (value) } }
            } }
        }
        label { "Title" input name="q" value=[filter.text.as_deref()]; }
    }
}

pub(super) fn overview(
    index: &Index,
    entry: &Entry,
    user: &SignedIn,
    next: &str,
    board: bool,
) -> Html {
    let Some(todo) = &entry.todo else {
        return html! {};
    };
    let children = index.children(&entry.id);
    html! { article.card.todo-preview data-item=(entry.id) {
        h2 { @if !board { (layout::kind_glyph(entry.kind)) " " } a href={"/items/" (entry.id)} { (&entry.title) } }
        div.todo-meta {
            @if !board && let Some(state) = layout::work_state(entry) { (layout::state_badge(state)) }
            (layout::progress(entry.progress))
            @if let Some(stage) = &todo.current_stage { span { (stage) } }
        }
        div.todo-meta {
            @if let Some(parent) = entry.parent.and_then(|id|index.get(&id)) { a href={"/items/" (parent.id)} { (&parent.title) } }
            (layout::due_date(todo.due,layout::today()))
            @if !children.is_empty() {
                @let subtree = index.rollup(&entry.id);
                span { (children.len()) (if children.len() == 1 { " child" } else { " children" }) " · subtree " (subtree.done) "/" (subtree.total) }
            }
            (layout::labels(&entry.tags, &Default::default()))
        }
        @if let Some(stage) = &todo.current_stage && todo.state == TodoState::Open {
            form data-advance-form method="post" action={"/items/" (entry.id) "/advance"} {
                (layout::version_fields(user,entry.hash)) input type="hidden" name="next" value=(next);
                button.small.secondary title=(stage) { "✓ " (stage) }
            }
        }
    } }
}
