//! The todo list and the routes that change stages and the state of a todo.

use axum::extract::{OriginalUri, Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use noted_core::{Hash, Progress, StageStatus, TodoState};
use serde::{Deserialize, Serialize};

use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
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

/// The form of `POST /items/{id}/stages/{sid}`. `app.js` sends the same fields with `fetch`.
#[derive(Debug, Clone, Deserialize)]
pub struct StageForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// The new status, for example `done`.
    #[serde(default)]
    pub status: String,
}

/// The JSON answer of `POST /items/{id}/stages/{sid}` to a request with
/// `Accept: application/json`; a form post is answered with a redirect to the item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageAnswer {
    /// The new hash of the item: the `hash` field of the next request.
    pub hash: Hash,
    /// The stage id.
    pub stage: String,
    /// The status of the stage now.
    pub status: StageStatus,
    /// The state of the todo now.
    pub state: TodoState,
    /// The progress of the todo now.
    pub progress: Progress,
}

/// The form of `POST /items/{id}/stages`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StagesForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// `add`, `rename`, `note`, `up`, `down` or `remove`.
    #[serde(default)]
    pub action: String,
    /// The stage id; not used by `add`.
    #[serde(default)]
    pub stage: String,
    /// The name for `add` and `rename`, the note for `note`.
    #[serde(default)]
    pub text: String,
}

/// The form of `POST /items/{id}/state`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StateForm {
    /// The hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// `cancel` or `reopen`.
    #[serde(default)]
    pub action: String,
}

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Redirect},
};
use layout::{Layout, Tab};
use maud::{Html, html};
use noted_core::{
    Entry, Expect, Index, Item, ItemId, Store, TodoFilter, TodoSort, TodoView,
    ops::{self, OpError, StagesEdit},
};

fn version_fields(user: &SignedIn, hash: Hash) -> Html {
    html! {(layout::csrf_field(user)) input type="hidden" name="hash" value=(hash);}
}

/// Renders progress and the versioned stage and state controls of this item.
pub(crate) fn stage_controls(user: &SignedIn, item: &Item, hash: Hash) -> Html {
    let Some(todo) = &item.todo else {
        return html! {};
    };
    let stages = format!("/items/{}/stages", item.id);
    let fields = version_fields(user, hash);
    html! {
        section.todo-stages data-stages {
            p { label.progress-label { strong { "This todo:" } (layout::progress(todo.progress())) } }
            @for (i, stage) in todo.stages.iter().enumerate() {
                @let url = format!("{stages}/{}", stage.id);
                @let status_form = html! {
                    form.stage-status data-stage-form method="post" action=(&url) {
                        (fields)
                        label { "Status" select name="status" {
                            @for value in StageStatus::ALL {
                                option value=(value) selected[value == stage.status] { (layout::stage_words(value)) }
                            }
                        } }
                        button { "Set status" }
                    }
                };
                section.stage-row data-stage-row=(&stage.id) {
                    form.stage-status data-stage-form method="post" action=(&url) {
                        (fields)
                        @let checked = stage.status == StageStatus::Done;
                        button name="status" value=(if checked { "not_started" } else { "done" })
                            class="small secondary" role="checkbox" aria-checked=(checked) aria-label=(&stage.name) { (if checked { "☑" } else { "☐" }) }
                    }
                    h3 { (&stage.name) @if !matches!(stage.status, StageStatus::Done | StageStatus::NotStarted) { " " (layout::stage_badge(stage.status)) } }
                    details data-protect-open {
                        summary { "Options" }
                        @if let Some(note) = &stage.note { p { (note) } }
                        (status_form)
                        @for (action, label, text) in [("rename", "Name", stage.name.as_str()),
                            ("note", "Note", stage.note.as_deref().unwrap_or_default())] {
                            form method="post" action=(&stages) {
                                (fields) input type="hidden" name="stage" value=(&stage.id);
                                label { (label) input name="text" value=(text); }
                                button name="action" value=(action) { "Save " (label) }
                            }
                        }
                        form method="post" action=(&stages) {
                            (fields) input type="hidden" name="stage" value=(&stage.id);
                            button name="action" value="up" disabled[i == 0] { "Move up" }
                            button name="action" value="down" disabled[i + 1 == todo.stages.len()] { "Move down" }
                            button name="action" value="remove" { "Remove" }
                        }
                    }
                }
            }
            form method="post" action=(&stages) {
                (fields) label { "Stage name" input name="text"; }
                button name="action" value="add" { "Add stage" }
            }
        }
    }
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
                (version_fields(user,entry.hash)) input type="hidden" name="next" value=(next);
                button.small.secondary title=(stage) { "✓ " (stage) }
            }
        }
    } }
}

/// Version and return path submitted by a board card or list row.
#[derive(Deserialize)]
pub struct AdvanceForm {
    hash: Option<String>,
    next: Option<String>,
}

enum Submission {
    Advance(AdvanceForm),
    Status(String, StageForm),
    Stages(StagesForm),
    State(StateForm),
}
enum ChangeOutcome {
    Applied,
    AlreadyDone,
}

enum Rejection {
    Stale,
    Invalid(String),
    AlreadyDone,
}
impl Submission {
    fn hash(&self) -> Option<&str> {
        match self {
            Self::Advance(f) => &f.hash,
            Self::Status(_, f) => &f.hash,
            Self::Stages(f) => &f.hash,
            Self::State(f) => &f.hash,
        }
        .as_deref()
    }
    fn description(&self, item: Option<&Item>) -> Html {
        let name = |id: &str| {
            item.and_then(|i| i.todo.as_ref())
                .and_then(|todo| todo.stages.iter().find(|s| s.id == id))
                .map_or("a removed stage", |s| s.name.as_str())
        };
        html! { @match self {
            Self::Advance(_) => { "You advanced the todo" },
            Self::Status(id, f) => { "You set \"" (name(id)) "\" to "
                @if let Some(status) = StageStatus::ALL.into_iter().find(|v| v.as_str() == f.status) {
                    (layout::stage_badge(status))
                } @else { "an unknown status" }
            },
            Self::Stages(f) => { @match f.action.as_str() {
                "add" => { "You added stage: " (&f.text) },
                "rename" => { "You renamed " (name(&f.stage)) " to " (&f.text) },
                "note" => { "You edited the note on " (name(&f.stage)) ": " (&f.text) },
                "up" | "down" => { "You moved " (name(&f.stage)) " " (&f.action) },
                "remove" => { "You removed " (name(&f.stage)) },
                _ => { "Unrecognized stage change" },
            } },
            Self::State(f) => { @match f.action.as_str() {
                "cancel" => { "You cancelled the todo" }, "reopen" => { "You reopened the todo" },
                _ => { "Unrecognized state change" },
            } },
        } }
    }
    fn fields(&self, id: ItemId) -> (String, Vec<(&str, &str)>) {
        match self {
            Self::Advance(f) => (
                format!("/items/{id}/advance"),
                vec![("next", f.next.as_deref().unwrap_or("/board"))],
            ),
            Self::Status(s, f) => (
                format!("/items/{id}/stages/{s}"),
                vec![("status", &f.status)],
            ),
            Self::Stages(f) => (
                format!("/items/{id}/stages"),
                vec![
                    ("stage", &f.stage),
                    ("action", &f.action),
                    ("text", &f.text),
                ],
            ),
            Self::State(f) => (format!("/items/{id}/state"), vec![("action", &f.action)]),
        }
    }
    fn apply(
        &self,
        store: &Store,
        item: &Item,
        hash: Hash,
        actor: &str,
    ) -> Result<ChangeOutcome, OpError> {
        let id = &item.id;
        let expect = Expect::Hash(hash);
        match self {
            Self::Advance(_) => {
                let todo = item.todo.as_ref().ok_or(OpError::NotATodo(*id))?;
                let Some(stage) = todo
                    .stages
                    .iter()
                    .find(|s| !matches!(s.status, StageStatus::Done | StageStatus::Skipped))
                else {
                    return Ok(ChangeOutcome::AlreadyDone);
                };
                ops::set_stage(store, id, &stage.id, StageStatus::Done, expect, actor)?;
            }
            Self::Status(s, f) => {
                let value = StageStatus::ALL
                    .into_iter()
                    .find(|v| v.as_str() == f.status)
                    .ok_or_else(|| {
                        invalid("status", "the submitted stage has an unknown status")
                    })?;
                ops::set_stage(store, id, s, value, expect, actor)?;
            }
            Self::State(f) => {
                let cancelled = match f.action.as_str() {
                    "cancel" => true,
                    "reopen" => false,
                    _ => return Err(invalid("action", "choose cancel or reopen for this todo")),
                };
                ops::set_cancelled(store, id, cancelled, expect, actor)?;
            }
            Self::Stages(f) => {
                let stage = f.stage.clone();
                let edit =
                    match f.action.as_str() {
                        "add" => StagesEdit::Add {
                            name: f.text.clone(),
                            after: None,
                        },
                        "rename" => StagesEdit::Rename {
                            stage,
                            name: f.text.clone(),
                        },
                        "note" => StagesEdit::SetNote {
                            stage,
                            note: (!f.text.is_empty()).then(|| f.text.clone()),
                        },
                        "remove" => StagesEdit::Remove { stage },
                        "up" | "down" => {
                            let todo = item.todo.as_ref().ok_or(OpError::NotATodo(*id))?;
                            let i = todo.stages.iter().position(|s| s.id == stage).ok_or_else(
                                || OpError::UnknownStage {
                                    item: *id,
                                    stage: stage.clone(),
                                },
                            )?;
                            StagesEdit::Move {
                                stage,
                                to: if f.action == "up" {
                                    i.saturating_sub(1)
                                } else {
                                    i + 1
                                },
                            }
                        }
                        _ => {
                            return Err(invalid(
                                "action",
                                "the submitted stage action is not recognized",
                            ));
                        }
                    };
                ops::edit_stages(store, id, edit, expect, actor)?;
            }
        }
        Ok(ChangeOutcome::Applied)
    }
}
fn invalid(key: &str, message: &str) -> OpError {
    OpError::Invalid(vec![noted_core::Problem {
        key: key.into(),
        message: message.into(),
    }])
}
fn current(store: &Store, id: &ItemId) -> Result<Option<(Item, Hash)>, OpError> {
    match ops::load_item(store, id) {
        Ok(value) => Ok(Some(value)),
        Err(OpError::NotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}
async fn submit(
    state: AppState,
    user: SignedIn,
    id: String,
    form: Submission,
    json: bool,
) -> Result<Response, PageError> {
    let id = id.parse().map_err(|_| PageError::NotFound)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |store, _| submit_change(store, &user, dashboard, id, &form, json))
        .await
}

fn submit_change(
    store: &Store,
    user: &SignedIn,
    dashboard: layout::Dashboard,
    id: ItemId,
    form: &Submission,
    json: bool,
) -> Result<Response, PageError> {
    let snapshot = current(store, &id)?;
    let error = |reason: Rejection, current: Option<&(Item, Hash)>| {
        let (status, message) = match &reason {
            Rejection::Stale => (
                StatusCode::CONFLICT,
                "This todo changed since the page was loaded",
            ),
            Rejection::Invalid(message) => (StatusCode::UNPROCESSABLE_ENTITY, message.as_str()),
            Rejection::AlreadyDone => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "all stages of this todo are already done",
            ),
        };
        let (url, fields) = form.fields(id);
        let frame = Layout {
            // v1.1 adapter: WP-110a replaces this body.
            editor: false,
            title: current.map_or("Todo", |(item, _)| &item.title),
            user: Some(user),
            tab: Some(Tab::Todos),
            store: dashboard,
        };
        let content = html! {
            section.card.todo-comparison {
                p.errors role="alert" { (message) }
                h2 { "Submitted change" }
                p { (form.description(current.map(|(item,_)|item))) }
                form data-draft method="post" action=(url) {
                    (layout::csrf_field(user)) input name="hash" type="hidden" value=[current.map(|(_, h)| h)];
                    @for (key, value) in fields {
                        input type="hidden" name=(key) value=(value);
                    }
                    @if !matches!(reason, Rejection::AlreadyDone) { button disabled[current.is_none()] { "Apply to current version" } }
                    a.btn.secondary href={"/items/" (id)} { "Back to todo" }
                }
                @if matches!(reason, Rejection::Stale) { h2 { "Current version" }
                @if let Some((item, hash)) = current { h3 { (&item.title) }
                    @if let Some(todo) = &item.todo && todo.state == TodoState::Cancelled { (layout::state_badge(layout::WorkState::Cancelled)) }
                    (stage_controls(user, item, *hash))
                } @else { p { "item does not exist" } } }
            }

        };
        (status, layout::page(&frame, content)).into_response()
    };
    let Some(hash) = form.hash().and_then(|h| h.parse().ok()) else {
        return Ok(error(
            Rejection::Invalid("the submitted item version is invalid".into()),
            snapshot.as_ref(),
        ));
    };
    let Some((item, _)) = snapshot.as_ref().filter(|(_, h)| *h == hash) else {
        return Ok(error(Rejection::Stale, snapshot.as_ref()));
    };
    match form.apply(store, item, hash, &user.actor) {
        Ok(ChangeOutcome::Applied) => (),
        Ok(ChangeOutcome::AlreadyDone) => {
            return Ok(error(Rejection::AlreadyDone, snapshot.as_ref()));
        }
        Err(e) if e.is_stale() => {
            return Ok(error(Rejection::Stale, current(store, &id)?.as_ref()));
        }
        Err(e) => {
            let message = match e {
                OpError::NotATodo(_) => "this item is not a todo".into(),
                OpError::UnknownStage { stage, .. } => {
                    format!("this todo has no stage named {stage:?}")
                }
                OpError::Invalid(problems) => problems
                    .iter()
                    .map(|p| match p.key.as_str() {
                        "action" | "status" => p.message.clone(),
                        _ => format!("{} {}", p.key, p.message),
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
                OpError::LastStage | OpError::Store(noted_core::StoreError::TooLarge { .. }) => {
                    e.to_string()
                }
                _ => return Err(e.into()),
            };
            return Ok(error(Rejection::Invalid(message), snapshot.as_ref()));
        }
    }
    if json && let Submission::Status(sid, _) = form {
        let latest = current(store, &id)?;
        if let Some((item, hash)) = &latest
            && let Some(todo) = &item.todo
            && let Some(stage) = todo.stages.iter().find(|s| s.id == *sid)
        {
            return Ok(Json(StageAnswer {
                hash: *hash,
                stage: sid.clone(),
                status: stage.status,
                state: todo.derived_state(),
                progress: todo.progress(),
            })
            .into_response());
        }
        return Ok(error(Rejection::Stale, latest.as_ref()));
    }
    if let Submission::Advance(f) = form {
        return Ok(Redirect::to(f.next.as_deref().unwrap_or("/board")).into_response());
    }
    Ok(Redirect::to(&format!("/items/{id}")).into_response())
}

/// Sets a stage status, optionally returning the stored snapshot as JSON.
pub async fn set_stage(
    State(state): State<AppState>,
    user: SignedIn,
    Path((id, sid)): Path<(String, String)>,
    headers: HeaderMap,
    CsrfForm(form): CsrfForm<StageForm>,
) -> Result<Response, PageError> {
    let json = headers
        .get("accept")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == "application/json"));
    submit(state, user, id, Submission::Status(sid, form), json).await
}
/// Changes the stages of a todo.
pub async fn edit_stages(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<StagesForm>,
) -> Result<Response, PageError> {
    submit(state, user, id, Submission::Stages(form), false).await
}
/// Cancels or reopens a todo.
pub async fn set_state(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<StateForm>,
) -> Result<Response, PageError> {
    submit(state, user, id, Submission::State(form), false).await
}

/// Advances the first open stage (WP-81).
pub async fn advance(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<AdvanceForm>,
) -> Result<Response, PageError> {
    if form.next.as_deref().is_some_and(|s| {
        !s.starts_with('/')
            || s.starts_with("//")
            || s.contains('\\')
            || !s.bytes().all(|b| b.is_ascii_graphic())
    }) {
        return Err(PageError::BadRequest("invalid return path".into()));
    }
    submit(state, user, id, Submission::Advance(form), false).await
}
