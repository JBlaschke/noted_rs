//! The sync pages; they exist only when the store has a remote (else 404).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use maud::{Html, html};
use noted_core::{StoreError, config::LocalConfig};
use noted_sync::{ActionKind, SyncError, SyncOptions, SyncReport, SyncStatus};
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::{CsrfForm, NoFields, SignedIn};
use crate::pages::layout::{self, Layout, PageError, Tab};

/// The form of `POST /sync/conflicts/{id}`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConflictForm {
    /// `restore` or `drop`.
    #[serde(default)]
    pub action: String,
}

/// `GET /sync`: remote, last sync, pending docs, parked conflicts.
pub async fn status(State(state): State<AppState>, user: SignedIn) -> Result<Response, PageError> {
    let status = state.blocking(|store, _| noted_sync::status(store)).await?;
    Ok(render(&state, &user, &status, None, None).into_response())
}

/// `POST /sync/run`: syncs now on a blocking thread and shows the report.
pub async fn run(
    State(state): State<AppState>,
    user: SignedIn,
    CsrfForm(_): CsrfForm<NoFields>,
) -> Result<Response, PageError> {
    let resolve = state.remote_resolver();
    let actor = user.actor.clone();
    let (status, report) = state
        .blocking(move |store, _| {
            let config = LocalConfig::load(store.dir()).map_err(|_| SyncError::State {
                path: store.state_dir().join("local.toml"),
                reason: "invalid local configuration".into(),
            })?;
            let remote = resolve(store)?;
            let options = SyncOptions {
                dry_run: false,
                blobs: config
                    .remote
                    .map_or_else(Default::default, |remote| remote.blobs),
                actor,
            };
            let report = noted_sync::sync(store, remote.as_ref(), &options)?;
            Ok::<_, SyncError>((noted_sync::status(store)?, report))
        })
        .await?;
    Ok(render(&state, &user, &status, Some(&report), None).into_response())
}

/// `POST /sync/conflicts/{id}`: restores or drops a parked conflict.
pub async fn conflict(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<ConflictForm>,
) -> Result<Response, PageError> {
    let restore = match form.action.as_str() {
        "restore" => true,
        "drop" => false,
        _ => {
            return conflict_error(
                &state,
                &user,
                StatusCode::UNPROCESSABLE_ENTITY,
                "choose restore or drop",
            )
            .await;
        }
    };
    let actor = user.actor.clone();
    let result = state
        .blocking(move |store, _| {
            if restore {
                noted_sync::restore_conflict(store, &id, &actor).map(|_| ())
            } else {
                noted_sync::drop_conflict(store, &id)
            }
        })
        .await;
    match result {
        Ok(()) => Ok(Redirect::to("/sync").into_response()),
        Err(SyncError::NoSuchConflict(_)) => Err(PageError::NotFound),
        Err(SyncError::Store(StoreError::Stale { .. })) => {
            conflict_error(
                &state,
                &user,
                StatusCode::CONFLICT,
                "the document changed during restore; review the current status before retrying",
            )
            .await
        }
        Err(error) => Err(error.into()),
    }
}

async fn conflict_error(
    state: &AppState,
    user: &SignedIn,
    code: StatusCode,
    message: &str,
) -> Result<Response, PageError> {
    let status = state.blocking(|store, _| noted_sync::status(store)).await?;
    Ok((code, render(state, user, &status, None, Some(message))).into_response())
}

fn render(
    state: &AppState,
    user: &SignedIn,
    status: &SyncStatus,
    report: Option<&SyncReport>,
    message: Option<&str>,
) -> Html {
    let pending = report.map_or(&status.pending, |report| &report.pending);
    layout::page(
        &Layout {
            title: "Sync",
            tab: Some(Tab::Sync),
            user: Some(user),
            has_remote: state.has_remote(),
        },
        html! {
            @if let Some(message) = message { p role="alert" { (message) } }
            dl {
                dt { "Remote" } dd { (status.remote.as_deref().unwrap_or("None")) }
                dt { "Last sync" }
                dd {
                    @if let Some(at) = status.last_sync { time datetime=(at) { (at) } }
                    @else { "Never" }
                }
            }
            form method="post" action="/sync/run" {
                (layout::csrf_field(user))
                button type="submit" { "Sync now" }
            }
            @if let Some(report) = report { (sync_report(report)) }
            section {
                h2 { "Pending paths (" (pending.len()) ")" }
                @if pending.is_empty() { p { "No pending changes" } }
                @else {
                    ul { @for path in pending { li { code { (path) } } } }
                }
            }
            section {
                h2 { "Parked conflicts (" (status.parked.len()) ")" }
                @if status.parked.is_empty() { p { "No parked conflicts" } }
                @else {
                    p { "Restore replaces the current local document with the parked version. Sync again to send it to the remote." }
                    ul {
                        @for conflict in &status.parked {
                            li {
                                code { (conflict.path) } " · " time datetime=(conflict.at) { (conflict.at) }
                                form method="post" action=(format!("/sync/conflicts/{}", conflict.id)) {
                                    (layout::csrf_field(user))
                                    button type="submit" name="action" value="restore" { "Restore locally" }
                                    button type="submit" name="action" value="drop" { "Drop" }
                                }
                            }
                        }
                    }
                }
            }
        },
    )
}

fn sync_report(report: &SyncReport) -> Html {
    html! {
        section {
            h2 { "Sync report" }
            dl {
                dt { "Pulled" } dd { (report.pulled) }
                dt { "Pushed" } dd { (report.pushed) }
                dt { "Merged" } dd { (report.merged) }
                dt { "Parked" } dd { (report.parked.len()) }
                dt { "Rounds" } dd { (report.rounds) }
            }
            @for path in &report.recovery {
                p { "Recovery copy: " code { (path.display()) } }
            }
            @if !report.actions.is_empty() {
                ul {
                    @for action in &report.actions {
                        li {
                            (match action.kind {
                                ActionKind::Pulled => "Pulled",
                                ActionKind::DeletedLocal => "Deleted locally",
                                ActionKind::Merged => "Merged",
                                ActionKind::Parked => "Parked local version",
                                ActionKind::Pushed => "Pushed",
                                ActionKind::DeletedRemote => "Deleted on remote",
                            }) ": " code { (action.path) }
                        }
                    }
                }
            }
        }
    }
}
