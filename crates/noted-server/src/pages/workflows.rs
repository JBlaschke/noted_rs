//! The workflow pages: list, show and edit stage templates (D8).

use axum::extract::{Path, State};
use axum::response::Response;
use serde::Deserialize;
use std::collections::HashMap;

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
        Self {
            hash: Some(h.to_string()),
            name: w.name.clone(),
            description: w.description.clone().unwrap_or_default(),
            stage_id: vec![],
            stage_name: w.stages.iter().map(|s| s.name.clone()).collect(),
            stage_description: w
                .stages
                .iter()
                .map(|s| s.description.clone().unwrap_or_default())
                .collect(),
            escaped_text: false,
        }
    }
    fn workflow(&self) -> Workflow {
        let optional = |s: &str| (!s.is_empty()).then(|| s.replace("\r\n", "\n"));
        Workflow {
            name: self.name.clone(),
            description: optional(&self.description),
            stages: self
                .stage_name
                .iter()
                .enumerate()
                .filter(|(_, name)| !name.trim().is_empty())
                .map(|(i, name)| StageDef {
                    // v1.1 adapter: WP-114 replaces this body.
                    id: None,
                    needs: vec![],
                    name: name.clone(),
                    description: self.stage_description.get(i).and_then(|s| optional(s)),
                })
                .collect(),
        }
    }
}
fn editor(
    user: &SignedIn,
    slug: &str,
    form: &WorkflowForm,
    version: Option<Hash>,
    stale: bool,
) -> Html {
    html! {
        form.card.workflow-editor data-draft method="post" action=(format!("/workflows/{slug}")) {
            (layout::csrf_field(user)) input type="hidden" name="hash" value=[version];
            p.page-muted { "Slug: " code { (slug) } }
            label { "Name" input name="name" value=(&form.name); }
            label { "Description" textarea name="description" { "\n" (&form.description) } }
            h2 { "Stages" }
            @for i in 0..=form.stage_name.len().max(form.stage_description.len()) {
                fieldset {
                    legend {
                        @if i == form.stage_name.len().max(form.stage_description.len()) {
                            "Add a stage"
                        } @else { "Stage " (i + 1) }
                    }
                    label { "Name" input name="stage_name" value=[form.stage_name.get(i)]; }
                    label { "Description" textarea name="stage_description" { "\n"
                        @if let Some(d) = form.stage_description.get(i) { (d) }
                    } }
                }
            }
            div.page-actions {
                button.btn { @if stale { "Apply to current version" } @else { "Save workflow" } }
                a.btn.secondary href="/workflows" { "Cancel" }
            }
        }
    }
}
fn frame<'a>(user: &'a SignedIn, state: &AppState, title: &'a str) -> Layout<'a> {
    Layout {
        editor: false,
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
            form.card.workflow-chooser method="get" action="/workflows" aria-labelledby="new-workflow" {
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
                            @for stage in workflow.stages {
                                li { span { (stage.name) }
                                    @if let Some(description) = stage.description {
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
        layout::page(&frame(&user, &state, "Workflows"), content),
    )
        .into_response())
}
/// Shows an existing or new workflow.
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
    Ok(layout::page(
        &frame(
            &user,
            &state,
            current
                .as_ref()
                .map_or("New workflow", |(workflow, _)| &workflow.name),
        ),
        editor(
            &user,
            &slug,
            &WorkflowForm::from_current(current.as_ref()),
            current.as_ref().map(|(_, hash)| *hash),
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
            editor: false,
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
            (editor(user, slug, form, current.map(|(_,h)|*h), stale))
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
    let workflow = form.workflow();
    // Compare the editable values: even an explicitly empty optional description
    // and a missing one look the same when their form comes back from the browser.
    let unchanged =
        current.is_some() && WorkflowForm::from_current(current.as_ref()).workflow() == workflow;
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

/// Workflow stages page.
pub async fn edit_stages(
    State(state): State<AppState>,
    _user: SignedIn,
    _path: axum::extract::Path<String>,
    _form: CsrfForm<WorkflowStagesForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Workflow stages",
        layout::Tab::Workflows,
        state.dashboard(),
    ))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn workflow_placeholders_use_native_session_and_csrf() {
        crate::app::dashboard_forms::assert_placeholders(&[(
            "POST",
            "/workflows/simple/stages",
            "Workflow stages",
        )])
        .await;
    }
}
