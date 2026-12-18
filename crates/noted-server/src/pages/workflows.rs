//! The workflow pages: list, show and edit stage templates (D8).

use axum::extract::{Path, State};
use axum::response::Response;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::layout::{self, PageError};

/// The form of `POST /workflows/{slug}`: one `stage_name` and one `stage_description` per
/// row; rows with an empty name are ignored.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WorkflowForm {
    /// The hash of the workflow file the form was made from; empty for a new workflow.
    #[serde(default)]
    pub hash: Option<String>,
    /// The name shown to users.
    #[serde(default)]
    pub name: String,
    /// The description, or empty.
    #[serde(default)]
    pub description: String,
    /// The stage names, in order.
    #[serde(default)]
    pub stage_name: Vec<String>,
    /// Stable ids parallel to the stage names.
    #[serde(default)]
    pub stage_id: Vec<String>,
    /// The stage descriptions, parallel to `stage_name`.
    #[serde(default)]
    pub stage_description: Vec<String>,
    /// Whether the workflow and stage descriptions use the form's NUL and backslash escapes.
    #[serde(default)]
    pub escaped_text: bool,
    /// Whether the form carries the needs of every row; without it the needs stay (v1.3).
    #[serde(default)]
    pub needs_present: bool,
    /// The stable key of each row, parallel to `stage_name` (v1.3).
    #[serde(default)]
    pub stage_key: Vec<String>,
    /// The needs of each row as `KEY` or `KEY,KEY2`, parallel to `stage_key` (v1.3).
    #[serde(default)]
    pub need: Vec<String>,
}

use axum::{
    extract::Query,
    http::StatusCode,
    response::{IntoResponse, Redirect},
};
use layout::{Layout, Tab};
use maud::{Html, html};
use noted_core::{DocPath, Expect, Hash, StageDef, Workflow, ops};

impl WorkflowForm {
    fn from_current(current: Option<&(Workflow, Hash)>) -> Self {
        let Some((w, h)) = current else {
            return Self::default();
        };
        let escaped_text = std::iter::once(w.description.as_deref())
            .chain(w.stages.iter().map(|s| s.description.as_deref()))
            .flatten()
            .any(|s| s.contains('\0'));
        let display = |value: Option<&str>| {
            let text = value.unwrap_or_default();
            if escaped_text {
                layout::escape_nuls(text)
            } else {
                text.to_owned()
            }
        };
        Self {
            hash: Some(h.to_string()),
            name: w.name.clone(),
            description: display(w.description.as_deref()),
            stage_name: w.stages.iter().map(|s| s.name.clone()).collect(),
            stage_id: w
                .stages
                .iter()
                .map(|s| s.id.clone().unwrap_or_default())
                .collect(),
            stage_description: w
                .stages
                .iter()
                .map(|s| display(s.description.as_deref()))
                .collect(),
            escaped_text,
            ..Self::default()
        }
    }

    fn description_value(
        &self,
        text: &str,
        original: Option<&String>,
    ) -> Result<Option<String>, String> {
        let value = layout::submitted_text(text, self.escaped_text)?;
        if original.is_some_and(|s| layout::lf(s) == value) {
            Ok(original.cloned())
        } else {
            Ok((!value.is_empty()).then_some(value))
        }
    }

    fn workflow(&self, current: Option<&Workflow>) -> Result<Workflow, String> {
        let old = current.map_or(&[][..], |w| w.stages.as_slice());
        let by_id: HashMap<_, _> = old
            .iter()
            .filter_map(|s| Some((s.id.as_deref()?, s)))
            .collect();
        if !by_id.is_empty()
            && (self.stage_id.len() != self.stage_name.len()
                || self.stage_description.len() != self.stage_name.len())
        {
            return Err("each stage row needs its submitted id, name and description; reload the workflow to recover its row ids".into());
        }
        let mut submitted_ids = HashSet::new();
        for id in self
            .stage_id
            .iter()
            .map(String::as_str)
            .filter(|id| !id.is_empty())
        {
            if !by_id.contains_key(id) || !submitted_ids.insert(id) {
                return Err(format!("unknown or repeated stage id {id}"));
            }
        }
        let mut used: HashSet<String> = by_id.keys().map(|s| (*s).to_owned()).collect();
        let mut stages = Vec::new();
        for (i, name) in self.stage_name.iter().enumerate() {
            if name.trim().is_empty() {
                continue;
            }
            let target = self.stage_id.get(i).filter(|s| !s.is_empty());
            let original = match target {
                Some(id) => by_id.get(id.as_str()).copied(),
                None => old.get(i).filter(|s| s.id.is_none()),
            };
            if target.is_none()
                && let Some(id) = old.get(i).and_then(|stage| stage.id.as_deref())
                && !submitted_ids.contains(id)
            {
                return Err(format!(
                    "missing id for stage row {}; reload the workflow to recover its row ids",
                    i + 1
                ));
            }
            let id = target.cloned().or_else(|| {
                if by_id.is_empty() || original.is_some() {
                    return None;
                }
                loop {
                    let candidate = noted_core::id::short_id();
                    if used.insert(candidate.clone()) {
                        return Some(candidate);
                    }
                }
            });
            stages.push(StageDef {
                id,
                name: name.clone(),
                needs: original.map(|s| s.needs.clone()).unwrap_or_default(),
                description: self.description_value(
                    self.stage_description.get(i).map_or("", String::as_str),
                    original.and_then(|s| s.description.as_ref()),
                )?,
            });
        }
        let retained: HashSet<_> = stages.iter().filter_map(|s| s.id.clone()).collect();
        for stage in &mut stages {
            stage.needs.retain(|id| retained.contains(id));
        }
        Ok(Workflow {
            name: self.name.clone(),
            description: self.description_value(
                &self.description,
                current.and_then(|w| w.description.as_ref()),
            )?,
            stages,
        })
    }
}

fn editor(
    user: &SignedIn,
    slug: &str,
    form: &WorkflowForm,
    current: Option<&Workflow>,
    rejected: bool,
) -> Html {
    let path = format!("/workflows/{slug}");
    // On rejection preserve the submitted parallel vectors, including missing controls.
    let rows = form
        .stage_name
        .len()
        .max(form.stage_description.len())
        .max(form.stage_id.len());
    html! {
        @if let Some(w) = current {
            div hidden {
                @for i in 0..w.stages.len() {
                    @let owner = format!("stage-options-{i}");
                    form id=(&owner) method="post" action={(&path) "/stages"} {
                        (layout::csrf_field(user))
                        (layout::version_field(form.hash.as_deref().unwrap_or_default(), Some(&owner)))
                        input type="hidden" name="stage" value=(i);
                    }
                }
            }
        }
        form.card.workflow-editor data-draft data-unsaved[rejected] method="post" action=(&path) {
            (layout::csrf_field(user)) (layout::version_field(form.hash.as_deref().unwrap_or_default(), None))
            @if form.escaped_text {input type="hidden" name="escaped_text" value="true";}
            p.page-muted { "Slug: " code { (slug) } }
            label { "Name" input name="name" value=(&form.name); }
            label { "Description" textarea name="description" { "\n" (&form.description) } }
            h2 { "Stages" }
            @for i in 0..rows + usize::from(!rejected) {
                fieldset id={"stage-" (i)} {
                    legend { @if i == rows { "Add a stage" } @else { "Stage " (i + 1) } }
                    @if !rejected || i < form.stage_id.len() {
                        input type="hidden" name="stage_id" value=(form.stage_id.get(i).map_or("",String::as_str));
                    }
                    @if !rejected || i < form.stage_name.len() {
                        label { "Name" input name="stage_name" value=[form.stage_name.get(i)]; }
                    }
                    @if !rejected || i < form.stage_description.len() {
                        (layout::editor_field(&layout::EditorField {
                            name: "stage_description",
                            value: form.stage_description.get(i).map_or("", String::as_str),
                            label: "Description", rows: 8, preview: false, item: None,
                        }))
                    }
                    @if let Some(w)=current && let Some(stage)=w.stages.get(i) {
                        @let owner=format!("stage-options-{i}");
                        details { summary {"Stage options"} fieldset {legend {"Needs"}
                            @for (j,other) in w.stages.iter().enumerate().filter(|(j,_)|*j!=i) {
                                label {input type="checkbox" form=(&owner) name="need" value=(j) checked[other.id.as_ref().is_some_and(|id|stage.needs.contains(id))]; (other.name)}
                            }
                            div.page-actions { button.btn form=(&owner) name="action" value="needs" {"Save needs"}
                                button.btn.secondary form=(&owner) name="action" value="up" disabled[i==0] {"Up"}
                                button.btn.secondary form=(&owner) name="action" value="down" disabled[i+1==w.stages.len()] {"Down"} }
                        } }
                    }
                }
            }
            div.page-actions {button.btn type="submit" {"Save workflow"} a.btn.secondary data-cancel href="/workflows" {"Cancel"} }
        }
    }
}
fn frame<'a>(user: &'a SignedIn, state: &AppState, title: &'a str) -> Layout<'a> {
    Layout {
        editor: true,
        title,
        tab: Some(Tab::Workflows),
        user: Some(user),
        store: state.dashboard(),
    }
}
/// The name and optional slug entered in the workflow chooser.
#[derive(Deserialize)]
pub struct WorkflowQuery {
    name: Option<String>,
    slug: Option<String>,
}
fn validate_slug(slug: &str) -> Result<(), PageError> {
    DocPath::workflow(slug)
        .map(|_| ())
        .map_err(|e| PageError::BadRequest(e.to_string()))
}
fn slug_from_name(name: &str) -> String {
    name.split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase()
}

/// Lists workflows and opens the editor for a new workflow name.
pub async fn list(
    State(state): State<AppState>,
    user: SignedIn,
    Query(query): Query<WorkflowQuery>,
) -> Result<Response, PageError> {
    if let (None, Some(slug)) = (&query.name, &query.slug) {
        validate_slug(slug)?;
        return Ok(Redirect::to(&format!("/workflows/{slug}")).into_response());
    }
    let name = query.name.as_deref().unwrap_or_default();
    let explicit_slug = query.slug.as_deref().unwrap_or_default();
    let mut message = None;
    if query.name.is_some() {
        let slug = if explicit_slug.is_empty() {
            slug_from_name(name)
        } else {
            explicit_slug.to_owned()
        };
        message = if name.trim().is_empty() {
            Some("enter a workflow name")
        } else if let Ok(path) = DocPath::workflow(&slug) {
            if state
                .blocking(move |store, _| store.read(&path))
                .await?
                .is_some()
            {
                Some("a workflow already uses this slug; enter a different slug")
            } else {
                let form = WorkflowForm {
                    name: name.to_owned(),
                    ..WorkflowForm::default()
                };
                return Ok(layout::page(
                    &frame(&user, &state, "New workflow"),
                    editor(&user, &slug, &form, None, false),
                )
                .into_response());
            }
        } else {
            Some("enter a slug with lowercase letters or digits separated by hyphens")
        };
    }
    let index = state.index().await?;
    let mut counts = HashMap::new();
    for entry in index.entries() {
        if let Some(slug) = entry
            .todo
            .as_ref()
            .and_then(|todo| todo.workflow.as_deref())
        {
            *counts.entry(slug).or_insert(0usize) += 1;
        }
    }
    let workflows = state
        .blocking(|store, _| ops::list_workflows(store))
        .await?;
    let content = html! {
        div.workflow-overview {
            form.card.workflow-chooser method="get" action="/workflows" aria-labelledby="new-workflow" data-unsaved[message.is_some()] {
                h2 id="new-workflow" { "New workflow" }
                @if let Some(message) = message { p.errors role="alert" { (message) } }
                label { "Name" input name="name" value=(name) required; }
                label { "Slug (optional)" input name="slug" value=(explicit_slug) aria-describedby="slug-hint"; }
                p.page-muted id="slug-hint" { "Leave blank to use the name." }
                button.btn { "Continue to stages" }
            }
            section.workflow-list aria-label="Workflow templates" {
                @for (slug, workflow) in workflows {
                    @let count = counts.get(slug.as_str()).copied().unwrap_or_default();
                    article.card.workflow-card {
                        header {
                            h2 { a href=(format!("/workflows/{slug}")) { (workflow.name) } }
                            span.badge { (count) @if count == 1 { " todo" } @else { " todos" } }
                        }
                        @if let Some(description) = workflow.description { p.page-muted { (description) } }
                        ol {
                            @for stage in &workflow.stages {
                                li { span { (stage.name) }
                                    @if !stage.needs.is_empty(){span.page-muted {"← " (workflow.stages.iter().filter(|s|s.id.as_ref().is_some_and(|id|stage.needs.contains(id))).map(|s|s.name.as_str()).collect::<Vec<_>>().join(", "))}}
                                    @if let Some(description) = &stage.description {
                                        span.page-muted { (description) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    let status = if message.is_some() {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        layout::page(
            &Layout {
                editor: false,
                ..frame(&user, &state, "Workflows")
            },
            content,
        ),
    )
        .into_response())
}
/// Shows an existing workflow or a creation form for an unused slug.
pub async fn show(
    State(state): State<AppState>,
    user: SignedIn,
    Path(slug): Path<String>,
) -> Result<Response, PageError> {
    validate_slug(&slug)?;
    let key = slug.clone();
    let current = state
        .blocking(move |s, _| ops::load_workflow(s, &key))
        .await?;
    let workflow = current.as_ref().map(|(workflow, _)| workflow);
    Ok(layout::page(
        &frame(&user, &state, workflow.map_or("New workflow", |w| &w.name)),
        editor(
            &user,
            &slug,
            &WorkflowForm::from_current(current.as_ref()),
            workflow,
            false,
        ),
    )
    .into_response())
}
/// Saves a workflow template against its submitted version.
pub async fn save(
    State(state): State<AppState>,
    user: SignedIn,
    Path(slug): Path<String>,
    CsrfForm(form): CsrfForm<WorkflowForm>,
) -> Result<Response, PageError> {
    validate_slug(&slug)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |store, _| save_template(store, &user, dashboard, &slug, &form))
        .await
}

fn save_template(
    store: &noted_core::Store,
    user: &SignedIn,
    dashboard: layout::Dashboard,
    slug: &str,
    form: &WorkflowForm,
) -> Result<Response, PageError> {
    let current = ops::load_workflow(store, slug)?;
    let error = |status, message: String, current: Option<&(Workflow, Hash)>| {
        let frame = Layout {
            editor: !form.stage_description.is_empty(),
            title: slug,
            user: Some(user),
            tab: Some(Tab::Workflows),
            store: dashboard,
        };
        let content = html! {
            @let stale = status == StatusCode::CONFLICT;
            p.errors role="alert" { @if stale { "This workflow changed since the page was loaded" } @else { (message) } }
            @if stale { section.card.workflow-comparison {
                h2 { "Current version" }
                @if let Some((workflow, _)) = current { h3 { (&workflow.name) } p { (workflow.description.as_deref().unwrap_or_default()) }
                    ol { @for stage in &workflow.stages { li { (&stage.name) " " (stage.description.as_deref().unwrap_or_default()) } } }
                }
                @else { p { "workflow does not exist" } }
            } h2 { "Submitted workflow" } }
            (editor(user, slug, form, None, true))
            a href={"/workflows/" (slug)} {"Reload workflow"}
        };
        (status, layout::page(&frame, content)).into_response()
    };
    let hash = match form
        .hash
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::parse::<Hash>)
        .transpose()
    {
        Ok(hash) => hash,
        Err(_) => {
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid workflow version".into(),
                current.as_ref(),
            ));
        }
    };
    if current.as_ref().map(|(_, h)| *h) != hash {
        return Ok(error(
            StatusCode::CONFLICT,
            "workflow changed".into(),
            current.as_ref(),
        ));
    }
    let old = current.as_ref().map(|(w, _)| w);
    let workflow = match form.workflow(old) {
        Ok(w) => w,
        Err(message) => {
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                message,
                current.as_ref(),
            ));
        }
    };
    let unchanged = old == Some(&workflow);
    if !unchanged
        && let Err(e) = ops::save_workflow(
            store,
            slug,
            &workflow,
            hash.map_or(Expect::Absent, Expect::Hash),
            &user.actor,
        )
    {
        if e.is_stale() {
            return Ok(error(
                StatusCode::CONFLICT,
                e.to_string(),
                ops::load_workflow(store, slug)?.as_ref(),
            ));
        }
        if matches!(
            e,
            ops::OpError::Invalid(_) | ops::OpError::Store(noted_core::StoreError::TooLarge { .. })
        ) {
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                e.to_string(),
                current.as_ref(),
            ));
        }
        return Err(e.into());
    }
    Ok(Redirect::to(&format!("/workflows/{slug}")).into_response())
}

/// Submitted fields for workflow stages.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WorkflowStagesForm {
    pub hash: String,
    pub action: String,
    pub stage: String,
    pub need: Vec<String>,
}

impl WorkflowStagesForm {
    fn apply(
        &self,
        store: &noted_core::Store,
        slug: &str,
        actor: &str,
    ) -> Result<usize, ops::OpError> {
        let invalid = |reason: &str| {
            ops::OpError::Invalid(vec![noted_core::Problem {
                key: "stages".into(),
                message: reason.into(),
            }])
        };
        let shown: Hash = self
            .hash
            .parse()
            .map_err(|_| invalid("invalid workflow version"))?;
        let (workflow, hash) = ops::load_workflow(store, slug)?
            .ok_or_else(|| ops::OpError::UnknownWorkflow(slug.to_owned()))?;
        if shown != hash {
            return Err(noted_core::StoreError::Stale {
                path: DocPath::workflow(slug).map_err(|_| invalid("invalid slug"))?,
                current: Some(hash),
            }
            .into());
        }
        let stages = &workflow.stages;
        let row = |s: &str| {
            s.parse::<usize>()
                .ok()
                .filter(|i| *i < stages.len())
                .ok_or_else(|| invalid("invalid stage row"))
        };
        let key = |i: usize| {
            stages[i]
                .id
                .clone()
                .map_or(ops::StageKey::Row(i), ops::StageKey::Id)
        };
        let i = row(&self.stage)?;
        let stage = key(i);
        let (edit, destination) = match self.action.as_str() {
            "up" if i > 0 => (ops::WorkflowEdit::Move { stage, to: i - 1 }, i - 1),
            "down" if i + 1 < stages.len() => (ops::WorkflowEdit::Move { stage, to: i + 1 }, i + 1),
            "needs" => {
                let needs = self
                    .need
                    .iter()
                    .map(|s| row(s).map(key))
                    .collect::<Result<_, _>>()?;
                (ops::WorkflowEdit::SetNeeds { stage, needs }, i)
            }
            _ => return Err(invalid("invalid stage action")),
        };
        ops::edit_workflow(store, slug, edit, Expect::Hash(shown), actor)?;
        Ok(destination)
    }
}

/// `POST /workflows/{slug}/preview`: the graph of a draft; writes nothing.
// v1.1 adapter: WP-139 replaces this body.
pub async fn preview(
    State(state): State<AppState>,
    _user: SignedIn,
    Path(_slug): Path<String>,
    CsrfForm(_form): CsrfForm<WorkflowForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Workflow preview",
        Tab::Workflows,
        state.dashboard(),
    ))
}

/// Changes prerequisites or order against the stage rows of the displayed version.
pub async fn edit_stages(
    State(state): State<AppState>,
    user: SignedIn,
    Path(slug): Path<String>,
    CsrfForm(form): CsrfForm<WorkflowStagesForm>,
) -> Result<Response, PageError> {
    validate_slug(&slug)?;
    let dashboard = state.dashboard();
    state.blocking(move |store, _| {
        let path = format!("/workflows/{slug}");
        let error = match form.apply(store, &slug, &user.actor) {
            Ok(to) => return Ok(Redirect::to(&format!("{path}#stage-{to}")).into_response()),
            Err(error) => error,
        };
        let status = match &error {
            e if e.is_stale() => StatusCode::CONFLICT,
            ops::OpError::UnknownWorkflow(_) => StatusCode::CONFLICT,
            ops::OpError::Invalid(_) | ops::OpError::StageCycle { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            _ => return Err(error.into()),
        };
        let current = ops::load_workflow(store, &slug)?;
        let content = html! {
            p.errors role="alert" { (error) }
            form.card method="post" action={(&path) "/stages"} data-draft data-unsaved {
                (layout::csrf_field(&user))
                (layout::version_field(&form.hash, None))
                label { "Stage row" input name="stage" value=(&form.stage); }
                @for n in &form.need { label { "Needed row" input name="need" value=(n); } }
                button.btn name="action" value=(&form.action) { "Retry " (&form.action) }
                @if current.is_some() { a.btn.secondary href=(&path) { "Reload workflow" } }
                @else { a.btn.secondary href="/workflows" { "Workflows" } }
            }
            @if let Some(current) = &current {
                (editor(&user, &slug, &WorkflowForm::from_current(Some(current)), Some(&current.0), false))
            }
        };
        let layout = Layout {editor: current.is_some(), user: Some(&user), title: &slug, tab: Some(Tab::Workflows), store: dashboard};
        Ok((status, layout::page(&layout, content)).into_response())
    }).await
}
