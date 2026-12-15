//! The workflow pages: list, show and edit stage templates (D8).

use axum::extract::{Path, State};
use axum::response::Response;
use serde::Deserialize;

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
    /// The stage descriptions, parallel to `stage_name`.
    #[serde(default)]
    pub stage_description: Vec<String>,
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
            stage_name: w.stages.iter().map(|s| s.name.clone()).collect(),
            stage_description: w
                .stages
                .iter()
                .map(|s| s.description.clone().unwrap_or_default())
                .collect(),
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
                    name: name.clone(),
                    description: self.stage_description.get(i).and_then(|s| optional(s)),
                })
                .collect(),
        }
    }
}
fn editor(user: &SignedIn, slug: &str, form: &WorkflowForm, version: Option<Hash>) -> Html {
    html! {
        form data-draft method="post" action=(format!("/workflows/{slug}")) {
            (layout::csrf_field(user)) input type="hidden" name="hash" value=[version];
            label { "Name" input name="name" value=(&form.name); }
            label { "Description" textarea name="description" { "\n" (&form.description) } }
            @for i in 0..=form.stage_name.len().max(form.stage_description.len()) {
                fieldset {
                    legend { "Stage " (i + 1) }
                    label { "Name" input name="stage_name" value=[form.stage_name.get(i)]; }
                    label { "Description" textarea name="stage_description" { "\n"
                        @if let Some(d) = form.stage_description.get(i) { (d) }
                    } }
                }
            }
            button { "Save workflow" }
        }
    }
}
fn frame<'a>(user: &'a SignedIn, state: &AppState, title: &'a str) -> Layout<'a> {
    Layout {
        title,
        tab: Some(Tab::Workflows),
        user: Some(user),
        store: state.dashboard(),
    }
}
/// A slug entered in the workflow chooser.
#[derive(Deserialize)]
pub struct WorkflowQuery {
    slug: Option<String>,
}
fn validate_slug(slug: &str) -> Result<(), PageError> {
    DocPath::workflow(slug)
        .map(|_| ())
        .map_err(|e| PageError::BadRequest(e.to_string()))
}
/// Lists workflows and opens the editor for a new slug.
pub async fn list(
    State(state): State<AppState>,
    user: SignedIn,
    Query(query): Query<WorkflowQuery>,
) -> Result<Response, PageError> {
    if let Some(slug) = query.slug {
        validate_slug(&slug)?;
        return Ok(Redirect::to(&format!("/workflows/{slug}")).into_response());
    }
    let entries = state.blocking(|s, _| ops::list_workflows(s)).await?;
    let content = html! {
        ul { @for (slug, workflow) in entries { li { a href=(format!("/workflows/{slug}")) { (workflow.name) } } } }
        form method="get" action="/workflows" {
            label { "Workflow slug" input name="slug" required; } button { "Open editor" }
        }
    };
    Ok(layout::page(&frame(&user, &state, "Workflows"), content).into_response())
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
        &frame(&user, &state, &slug),
        editor(
            &user,
            &slug,
            &WorkflowForm::from_current(current.as_ref()),
            current.map(|(_, hash)| hash),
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
            title: slug,
            user: Some(user),
            tab: Some(Tab::Workflows),
            store: dashboard,
        };
        let content = html! {
            p { (message) } h2 { "Submitted workflow" }
            p { "Submitted version: " (form.hash.as_deref().unwrap_or("new workflow")) }
            (editor(user, slug, form, current.map(|(_,h)|*h)))
            h2 { "Current workflow" }
            @if let Some((workflow, _)) = current { pre { (String::from_utf8_lossy(&workflow.to_bytes())) } }
            @else { p { "workflow does not exist" } }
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
        Err(e) => {
            return Ok(error(
                StatusCode::UNPROCESSABLE_ENTITY,
                e.to_string(),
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
