use super::graph::{stage_url, tracker};
use crate::render::{MarkdownPage, RenderCtx};
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use noted_core::{Hash, Progress, StageStatus, Todo, TodoState, graph};
use serde::{Deserialize, Serialize};

use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::layout::{self, PageError};

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Redirect},
};
use layout::{Layout, Tab};
use maud::{Html, html};
use noted_core::{
    Expect, Index, Item, ItemId, Store,
    ops::{self, OpError, StagesEdit},
};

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
    /// Dependencies submitted in row order.
    #[serde(default)]
    pub need: Vec<String>,
    /// Whether the text uses the NUL escape codec.
    #[serde(default)]
    pub escaped_text: bool,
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

/// Renders progress and the versioned stage and state controls of this item.
pub(crate) fn stage_controls(
    user: &SignedIn,
    item: &Item,
    hash: Hash,
    open: Option<&str>,
    ctx: &RenderCtx<'_>,
) -> Html {
    let Some(todo) = &item.todo else {
        return html! {};
    };
    let stages = format!("/items/{}/stages", item.id);
    let fields = layout::version_fields(user, hash);
    let links = graph::tracker_links(ctx.index, &item.id);
    let graph = graph::layout(&todo.stages, links.parent.is_some(), links.child_count);
    let show_graph = ctx
        .index
        .get(&item.id)
        .is_some_and(|entry| entry.todo.is_some())
        && (links.parent.is_some()
            || links.child_count > 0
            || match &graph {
                Some(layout) => !layout.edges.is_empty(),
                None => todo.stages.iter().any(|s| {
                    !s.needs.is_empty() && !graph::effective_needs(todo, &s.id).is_empty()
                }),
            });
    let markdown = MarkdownPage::new(*ctx);
    let mut occurrences = std::collections::HashMap::<&str, usize>::new();
    let selected = open
        .and_then(|id| todo.stage(id))
        .or_else(|| todo.next_stage());
    html! {
        section.todo-stages data-stages {
            h2 { "Stages" }
            p { label.progress-label { strong { "This todo:" } " "
                @if todo.stages.is_empty() { span.progress { "0/0" } } @else { (layout::progress(todo.progress())) }
            } }
            div data-tracker { @if show_graph { (tracker(&item.id,todo,&links,graph.as_ref())) } }
            @for (i, stage) in todo.stages.iter().enumerate() {
                @let occurrence = occurrences.entry(&stage.id).and_modify(|n| *n += 1).or_default();
                @let key = format!("{occurrence}:{}", stage.id);
                @let hint = format!("hint-stage-{key}");
                @let url = format!("{stages}/{}", stage.id);
                @let waits = graph::waiting_for(todo,&stage.id);
                @let needs = graph::effective_needs(todo,&stage.id);
                @let status_form = html! {
                    form.stage-status.stage-option data-stage-form method="post" action=(&url) {
                        (fields)
                        label { "Status" select name="status" {
                            @for value in StageStatus::ALL {
                                option value=(value) selected[value == stage.status] { (layout::stage_words(value)) }
                            }
                        } }
                        button { "Set status" }
                    }
                };
                details.stage-row id=[(*occurrence == 0).then(||format!("stage-{}",stage.id))] data-stage-row=(&stage.id) open[selected.is_some_and(|s| std::ptr::eq(s, stage))] {
                    summary data-stage-summary {
                        form.stage-status data-stage-form method="post" action=(&url) {
                            (fields)
                            @let checked = stage.status == StageStatus::Done;
                            button name="status" value=(if checked { "not_started" } else { "done" }) disabled[!waits.is_empty()]
                                class="small secondary" role="checkbox" aria-checked=(checked) aria-label=(&stage.name)
                                aria-describedby=[(!waits.is_empty()).then_some(&hint)] { (if checked { "☑" } else { "☐" }) }
                        }
                        strong { (&stage.name) }
                        @if !matches!(stage.status, StageStatus::Done | StageStatus::NotStarted) { " " (layout::stage_badge(stage.status)) }
                        " " span.stage-excerpt id=(&hint) {
                            @if !waits.is_empty() { "waiting for " (waits.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")) }
                            @else if let Some(line) = stage.note.as_deref().and_then(|n| n.lines().next()) { (line) }
                        }
                    }
                    @if let Some(note) = &stage.note { div.markdown { (Html::from_already_escaped(markdown.render(note,Some(&format!("stage:{key}"))))) } }
                    p { (needs_line(todo,&needs)) }
                    a href={(&url) "/text"} { "Edit text" }
                    details data-protect-open data-stage-controls {
                        summary { "Options" }
                        div.stage-options {
                        (status_form)
                        form.stage-option method="post" action=(&stages) {
                            (fields) input type="hidden" name="stage" value=(&stage.id);
                            label { "Name" input name="text" value=(&stage.name); }
                            button name="action" value="rename" { "Save name" }
                        }
                        form.stage-option method="post" action=(&stages) {
                            (fields) input type="hidden" name="stage" value=(&stage.id);
                            fieldset { legend { "Needs" } @for other in todo.stages.iter().filter(|s| s.id != stage.id) {
                                label { input type="checkbox" name="need" value=(&other.id) checked[needs.contains(&other.id.as_str())]; (&other.name) }
                            } }
                            button name="action" value="needs" { "Save needs" }
                        }
                        form.stage-option.stage-order method="post" action=(&stages) {
                            (fields) input type="hidden" name="stage" value=(&stage.id);
                            button.secondary name="action" value="up" disabled[i == 0] { "Move up" }
                            button.secondary name="action" value="down" disabled[i + 1 == todo.stages.len()] { "Move down" }
                            button.secondary name="action" value="remove" { "Remove" }
                        }
                        }
                    }
                }
            }
            form.stage-add method="post" action=(&stages) {
                (fields) label { "Stage name" input name="text"; }
                button name="action" value="add" { "Add stage" }
            }
        }
    }
}

fn needs_line(todo: &Todo, ids: &[&str]) -> String {
    let names: Vec<_> = todo
        .stages
        .iter()
        .filter(|s| ids.contains(&s.id.as_str()))
        .map(|s| s.name.as_str())
        .collect();
    format!(
        "Needs: {}",
        if names.is_empty() {
            "none".into()
        } else {
            names.join(", ")
        }
    )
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
    Added(Option<Hash>),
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
                "needs" => { "You changed the prerequisites of " (name(&f.stage)) ": " (f.need.iter().map(|s| name(s)).collect::<Vec<_>>().join(", ")) },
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
                [
                    ("stage", f.stage.as_str()),
                    ("action", f.action.as_str()),
                    ("text", f.text.as_str()),
                ]
                .into_iter()
                .chain(f.need.iter().map(|s| ("need", s.as_str())))
                .collect(),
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
                let Some(stage) = todo.next_stage() else {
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
                let edit = match f.action.as_str() {
                    "add" => StagesEdit::Add {
                        name: f.text.clone(),
                        after: None,
                    },
                    "rename" => StagesEdit::Rename {
                        stage,
                        name: f.text.clone(),
                    },
                    "needs" => StagesEdit::SetNeeds {
                        stage,
                        needs: f.need.clone(),
                    },
                    "note" => {
                        let text = layout::submitted_text(&f.text, f.escaped_text)
                            .map_err(|e| invalid("text", &e))?;
                        // submit_change has checked this snapshot against the posted hash.
                        // A native textarea normalizes even an untouched note to LF.
                        if let Some(old) = item.todo.as_ref().and_then(|todo| todo.stage(&stage))
                            && text == layout::lf(old.note.as_deref().unwrap_or_default())
                        {
                            return Ok(ChangeOutcome::Applied);
                        }
                        StagesEdit::SetNote {
                            stage,
                            note: (!text.is_empty()).then_some(text),
                        }
                    }
                    "remove" => StagesEdit::Remove { stage },
                    "up" | "down" => {
                        let todo = item.todo.as_ref().ok_or(OpError::NotATodo(*id))?;
                        let i =
                            todo.stages
                                .iter()
                                .position(|s| s.id == stage)
                                .ok_or_else(|| OpError::UnknownStage {
                                    item: *id,
                                    stage: stage.clone(),
                                })?;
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
                let change = ops::edit_stages(store, id, edit, expect, actor)?;
                if f.action == "add" {
                    return Ok(ChangeOutcome::Added(change.hash));
                }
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
        .blocking(move |store, index| {
            submit_change(store, index, &user, dashboard, id, &form, json)
        })
        .await
}

fn submit_change(
    store: &Store,
    index: &Index,
    user: &SignedIn,
    dashboard: layout::Dashboard,
    id: ItemId,
    form: &Submission,
    json: bool,
) -> Result<Response, PageError> {
    let submitted_hash = form.hash().and_then(|h| h.parse().ok());
    let for_comparison = || match current(store, &id) {
        Err(
            OpError::Unreadable { .. }
            | OpError::Store(noted_core::StoreError::TooLarge { .. })
            | OpError::Invalid(_),
        ) if submitted_hash.is_some()
            && matches!(form, Submission::Stages(f) if f.action == "note") =>
        {
            Ok(None)
        }
        result => result,
    };
    let snapshot = for_comparison()?;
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
        if let Submission::Stages(f) = form
            && f.action == "note"
        {
            return note_page(
                user,
                dashboard,
                id,
                current,
                &f.stage,
                Some(f),
                Some((status, message)),
            );
        }
        if let Submission::State(f) = form
            && current.is_some()
        {
            let draft = super::item::Draft {
                status,
                reason: message.to_owned(),
                hash: f.hash.clone(),
                typed: super::item::Typed::State(f.action.clone()),
            };
            return super::item::item_response(
                store,
                index,
                user,
                dashboard.clone(),
                id,
                &Default::default(),
                status,
                Some(&draft),
            )
            .unwrap_or_else(IntoResponse::into_response);
        }
        let (url, fields) = form.fields(id);
        let frame = Layout {
            editor: false,
            title: current.map_or("Todo", |(item, _)| &item.title),
            user: Some(user),
            tab: Some(Tab::Items),
            store: dashboard,
        };
        let content = html! {
            section.card.todo-comparison {
                p.errors role="alert" { (message) }
                h2 { "Submitted change" }
                p { (form.description(current.map(|(item,_)|item))) }
                form data-draft data-unsaved method="post" action=(url) {
                    @if let Some((_, hash)) = current { (layout::version_fields(user, *hash)) }
                    @else { (layout::csrf_field(user)) input type="hidden" name="hash"; }
                    @for (key, value) in fields {
                        input type="hidden" name=(key) value=(value);
                    }
                    @if !matches!(reason, Rejection::AlreadyDone) { button disabled[current.is_none()] { "Apply to current version" } }
                    @if json && let Submission::Status(sid, _) = form {
                        a.btn.secondary href={"#stage-" (sid)} { "Return to open forms" }
                    } @else { a.btn.secondary href={"/items/" (id)} { "Back to todo" } }
                }
                @if matches!(reason, Rejection::Stale) { h2 { "Current version" }
                @if let Some((item, hash)) = current { h3 { (&item.title) }
                    @if let Some(todo) = &item.todo && todo.state == TodoState::Cancelled { (layout::state_badge(layout::WorkState::Cancelled)) }
                    @let budget = std::cell::RefCell::new(crate::render::page_budget());
                    @let ctx = RenderCtx {index, resources: &item.resources, budget: &budget};
                    @let page = MarkdownPage::new(ctx);
                    @let embedded = json || matches!(form, Submission::Advance(_));
                    div.markdown { (Html::from_already_escaped(page.render(&item.body, embedded.then_some("review:body")))) }
                    @if embedded {
                        @if let Some(todo) = &item.todo {
                            h4 { "Stages" } (layout::progress(todo.progress()))
                            @for (i, stage) in todo.stages.iter().enumerate() {
                                p { strong { (&stage.name) } " " (layout::stage_badge(stage.status)) }
                                p { (needs_line(todo,&graph::effective_needs(todo,&stage.id))) }
                                @if let Some(note) = &stage.note {
                                    div.markdown { (Html::from_already_escaped(page.render(note,Some(&format!("review:stage:{i}"))))) }
                                }
                            }
                        }
                    } @else { (stage_controls(user, item, *hash, None, &ctx)) }
                    @for (i,resource) in item.resources.iter().enumerate() { @if let Some(note) = &resource.note {
                        @let region = if embedded { format!("review:resource:{i}") } else { format!("resource:{i}") };
                        div.markdown { (Html::from_already_escaped(page.render(note,Some(&region)))) }
                    } }
                } @else { p { "item does not exist" } } }
            }

        };
        (status, layout::page(&frame, content)).into_response()
    };
    let Some(hash) = submitted_hash else {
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
        Ok(ChangeOutcome::Added(version)) => {
            // The op generates the new id and appends the stage. Never redirect to a
            // different writer's addition if another change raced the response.
            if let Some((added, observed)) = current(store, &id)?
                && Some(observed) == version
                && let Some(stage) = added.todo.as_ref().and_then(|todo| todo.stages.last())
            {
                return Ok(Redirect::to(&stage_url(&id, &stage.id)).into_response());
            }
            return Ok(Redirect::to(&format!("/items/{id}")).into_response());
        }
        Ok(ChangeOutcome::AlreadyDone) => {
            return Ok(error(Rejection::AlreadyDone, snapshot.as_ref()));
        }
        Err(e) if e.is_stale() => {
            return Ok(error(Rejection::Stale, for_comparison()?.as_ref()));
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
                OpError::Waiting { .. }
                | OpError::StageCycle { .. }
                | OpError::LastStage
                | OpError::Store(noted_core::StoreError::TooLarge { .. }) => e.to_string(),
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
    if let Submission::Stages(f) = form {
        let target = if f.action == "remove" {
            item.todo
                .as_ref()
                .and_then(|todo| todo.stages.iter().find(|s| s.id != f.stage))
                .map(|s| s.id.as_str())
        } else {
            Some(f.stage.as_str())
        };
        if let Some(sid) = target {
            return Ok(Redirect::to(&stage_url(&id, sid)).into_response());
        }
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

/// Stage text page.
pub async fn text_form(
    State(state): State<AppState>,
    user: SignedIn,
    Path((id, sid)): Path<(String, String)>,
) -> Result<Response, PageError> {
    let id = id.parse().map_err(|_| PageError::NotFound)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |store, _| {
            let snapshot = current(store, &id)?.ok_or(PageError::NotFound)?;
            if snapshot
                .0
                .todo
                .as_ref()
                .and_then(|todo| todo.stage(&sid))
                .is_none()
            {
                return Err(PageError::NotFound);
            }
            Ok(note_page(
                &user,
                dashboard,
                id,
                Some(&snapshot),
                &sid,
                None,
                None,
            ))
        })
        .await
}

fn note_page(
    user: &SignedIn,
    dashboard: layout::Dashboard,
    id: ItemId,
    current: Option<&(Item, Hash)>,
    sid: &str,
    draft: Option<&StagesForm>,
    issue: Option<(StatusCode, &str)>,
) -> Response {
    let todo = current.and_then(|(item, _)| item.todo.as_ref());
    let stage = todo.and_then(|todo| todo.stage(sid));
    let note = stage.and_then(|s| s.note.as_deref()).unwrap_or_default();
    let (raw, already_escaped) = draft.map_or((note, false), |f| (f.text.as_str(), f.escaped_text));
    let escaped = already_escaped || raw.contains('\0');
    let value = if already_escaped {
        raw.replace('\0', r"\0")
    } else if escaped {
        layout::escape_nuls(raw)
    } else {
        raw.to_owned()
    };
    let status = issue.map_or(StatusCode::OK, |(code, _)| code);
    let frame = Layout {
        editor: true,
        title: current.map_or("Stage text", |(item, _)| &item.title),
        user: Some(user),
        tab: Some(Tab::Items),
        store: dashboard,
    };
    let unsaved = draft.is_some();
    let item_title = current.map(|(item, _)| item.title.as_str());
    let body = html! {
        @if let Some((_, reason)) = issue { p.errors role="alert" { (reason) } }
        @if status == StatusCode::CONFLICT && stage.is_some() {
            section.card { h2 { "Current text" } pre.stage-current-text { "\n" (if note.contains('\0') { layout::escape_nuls(note) } else { note.to_owned() }) } }
        }
        form.item-editor.editor-page.card method="post" action={"/items/" (id) "/stages"} data-draft data-unsaved[unsaved] {
            @if let Some((_, hash)) = current { (layout::version_fields(user, *hash)) } @else { (layout::csrf_field(user)) }
            input type="hidden" name="action" value="note"; input type="hidden" name="stage" value=(sid);
            @if escaped { input type="hidden" name="escaped_text" value="true"; span { (r"Use \0 for NUL and \\ for a backslash.") } }
            div.editor-bar {
                div.editor-title {
                    nav.breadcrumb aria-label="Breadcrumb" { a href="/items" { "Items" }
                        @if let Some(title) = item_title { " " span aria-hidden="true" { "/" } " " a href={"/items/" (id)} { (title) } }
                        @if let Some(s) = stage { " " span aria-hidden="true" { "/" } " " span aria-current="page" { (&s.name) } }
                    }
                    @if let (Some(todo), Some(s)) = (todo, stage) { (layout::stage_badge(s.status)) span.page-muted { (needs_line(todo, &graph::effective_needs(todo, sid))) } }
                    @else if current.is_none() { span.page-muted { "The current item is unavailable" } }
                    @else { span.page-muted { "This stage no longer exists" } }
                }
                span.editor-unsaved role="status" hidden[!unsaved] { "● unsaved" }
                div role="group" aria-label="Editor settings" {}
                (layout::button_row(vec![
                    html! { button disabled[stage.is_none()] { "Save" } },
                    html! { a.btn.secondary data-cancel href=(stage_url(&id, sid)) { "Cancel" } },
                ]))
            }
            div.editor-grid {
                (layout::editor_field(&layout::EditorField { name: "text", value: &value, label: "Stage text", preview: true, item: Some(&id), rows: 8 }))
            }
        }
    };
    (status, layout::page(&frame, body)).into_response()
}
