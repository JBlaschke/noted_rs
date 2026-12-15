//! The todo list and the routes that change stages and the state of a todo.

use axum::extract::{Path, Query, State};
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
    Expect, Index, Item, ItemId, Store, TodoFilter, TodoSort, TodoView,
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
            p { (todo.derived_state()) " " label.progress-label { "This todo: " (layout::progress(todo.progress())) } }
            @for (i, stage) in todo.stages.iter().enumerate() {
                @let url = format!("{stages}/{}", stage.id);
                @let simple = todo.stages.len() == 1 && stage.name == "Done";
                @let status_form = html! {
                    form.stage-status data-stage-form method="post" action=(&url) {
                        (fields)
                        label { "Status" select name="status" {
                            @for value in StageStatus::ALL {
                                option value=(value) selected[value == stage.status] { (value) }
                            }
                        } }
                        button { "Set status" }
                    }
                };
                section.stage-row data-stage-row=(&stage.id) {
                    h3 { (&stage.name) }
                    @if let Some(note) = &stage.note { p { (note) } }
                    @if !simple { (status_form) }
                    form.stage-status data-stage-form method="post" action=(&url) {
                        (fields)
                        @let checked = simple && stage.status == StageStatus::Done;
                        button name="status" value=(if checked { "not_started" } else { "done" })
                            role=[simple.then_some("checkbox")] aria-checked=[simple.then_some(checked)]
                            aria-label=[simple.then_some("Done")] { "Done" }
                    }
                    details data-protect-open {
                        @if simple {
                            summary { "Stage options: " span.stage-status-text { (stage.status) } }
                            (status_form)
                        } @else { summary { "Edit stage" } }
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
            form method="post" action=(format!("/items/{}/state", item.id)) {
                (fields)
                @if todo.state == TodoState::Cancelled { button name="action" value="reopen" { "Reopen" } }
                @else { button name="action" value="cancel" { "Cancel todo" } }
            }
        }
    }
}

/// Lists filtered todos with controls that work without a script.
pub async fn list(
    State(state): State<AppState>,
    user: SignedIn,
    Query(query): Query<TodosQuery>,
) -> Result<Response, PageError> {
    let views = [
        TodoView::Open,
        TodoView::Active,
        TodoView::Blocked,
        TodoView::Done,
        TodoView::Cancelled,
        TodoView::All,
    ];
    let sorts = [TodoSort::Due, TodoSort::Updated, TodoSort::Tree];
    let filter = TodoFilter {
        view: views
            .into_iter()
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
    let controls = html! {
        form action="/todos" method="get" {
            label { "View" select data-autosubmit name="view" {
                @for v in views { option value=(v.as_str()) selected[v == filter.view] { (v.as_str()) } }
            } }
            label { "Sort" select data-autosubmit name="sort" {
                @for v in sorts { option value=(v.as_str()) selected[v == filter.sort] { (v.as_str()) } }
            } }
            @for (name, label, value) in [("tag", "Tag", &filter.tag), ("workflow", "Workflow", &filter.workflow), ("q", "Title", &filter.text)] {
                label { (label) input name=(name) value=[value.as_deref()]; }
            }
            button { "Filter" }
        }
    };
    let items = state
        .blocking(move |store, _| {
            let index = Index::build(store)?;
            index
                .todos(&filter)
                .into_iter()
                .filter_map(|id| match ops::load_item(store, &id) {
                    Err(OpError::NotFound(_)) => None,
                    r => Some(r),
                })
                .collect::<Result<Vec<_>, OpError>>()
        })
        .await?;
    let frame = Layout {
        title: "Todos",
        user: Some(&user),
        tab: Some(Tab::Todos),
        store: state.dashboard(),
    };
    let content = html! {
        (controls)
        @for (item, hash) in items {
            article data-item=(item.id) {
                h2 { a href=(format!("/items/{}", item.id)) { (&item.title) } }
                (stage_controls(&user, &item, hash))
            }
        }
    };
    Ok(layout::page(&frame, content).into_response())
}

enum Submission {
    Status(String, StageForm),
    Stages(StagesForm),
    State(StateForm),
}
impl Submission {
    fn hash(&self) -> Option<&str> {
        match self {
            Self::Status(_, f) => &f.hash,
            Self::Stages(f) => &f.hash,
            Self::State(f) => &f.hash,
        }
        .as_deref()
    }
    fn fields(&self, id: ItemId) -> (String, Vec<(&str, &str)>) {
        match self {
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
    fn apply(&self, store: &Store, item: &Item, hash: Hash, actor: &str) -> Result<(), OpError> {
        let id = &item.id;
        let expect = Expect::Hash(hash);
        match self {
            Self::Status(s, f) => {
                let value = StageStatus::ALL
                    .into_iter()
                    .find(|v| v.as_str() == f.status)
                    .ok_or_else(|| invalid("status", "unknown status"))?;
                ops::set_stage(store, id, s, value, expect, actor)?;
            }
            Self::State(f) => {
                let cancelled = match f.action.as_str() {
                    "cancel" => true,
                    "reopen" => false,
                    _ => return Err(invalid("action", "unknown state action")),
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
                        _ => return Err(invalid("action", "unknown stage action")),
                    };
                ops::edit_stages(store, id, edit, expect, actor)?;
            }
        }
        Ok(())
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
    let error = |status, message: String, current: Option<&(Item, Hash)>| {
        let (url, fields) = form.fields(id);
        let frame = Layout {
            title: "Todo",
            user: Some(user),
            tab: Some(Tab::Todos),
            store: dashboard,
        };
        let content = html! {
            p { (message) } h2 { "Submitted change" }
            p { "Submitted version: " (form.hash().unwrap_or("missing")) }
            form data-draft method="post" action=(url) {
                (layout::csrf_field(user)) input name="hash" type="hidden" value=[current.map(|(_, h)| h)];
                @for (key, value) in fields { label { (key) input name=(key) value=(value); } }
                button disabled[current.is_none()] { "Apply to current version" }
            }
            h2 { "Current version" }
            @if let Some((item, hash)) = current { h3 { (&item.title) } (stage_controls(user, item, *hash)) }
            @else { p { "item does not exist" } }
        };
        (status, layout::page(&frame, content)).into_response()
    };
    let Some(hash) = form.hash().and_then(|h| h.parse().ok()) else {
        return Ok(error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid item hash".into(),
            snapshot.as_ref(),
        ));
    };
    let Some((item, _)) = snapshot.as_ref().filter(|(_, h)| *h == hash) else {
        return Ok(error(
            StatusCode::CONFLICT,
            "item changed".into(),
            snapshot.as_ref(),
        ));
    };
    if let Err(e) = form.apply(store, item, hash, &user.actor) {
        if e.is_stale() {
            return Ok(error(
                StatusCode::CONFLICT,
                e.to_string(),
                current(store, &id)?.as_ref(),
            ));
        }
        if matches!(
            e,
            OpError::Invalid(_)
                | OpError::Store(noted_core::StoreError::TooLarge { .. })
                | OpError::LastStage
                | OpError::UnknownStage { .. }
                | OpError::NotATodo(_)
        ) {
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                e.to_string(),
                snapshot.as_ref(),
            ));
        }
        return Err(e.into());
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
        return Ok(error(
            StatusCode::CONFLICT,
            "stage no longer exists".into(),
            latest.as_ref(),
        ));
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
    _: SignedIn,
    _: CsrfForm<crate::auth::NoFields>,
) -> Response {
    layout::not_implemented("Advance todo", Tab::Todos, state.dashboard())
}
