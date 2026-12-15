//! The item pages: show, create, edit, move, delete (WP-32) and the resource routes (WP-52).
//!
//! Every form that changes an item carries the item's `hash`. The fields of the form structs
//! below belong to the work package that implements the handler.

// Stub of WP-00: WP-32 and WP-52 implement this file and remove this attribute.
#![allow(unused_variables, dead_code)]

use axum::extract::{Path, Query, State};
use axum::response::Response;
use serde::Deserialize;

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
}

/// The form of `POST /items/{id}/move`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MoveForm {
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

/// `GET /items/{id}`: breadcrumb, stages, rendered body, resources, backlinks, children.
pub async fn show(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Item"))
}

/// `GET /items/new?parent=&kind=`: the form for a new item.
pub async fn new_form(
    State(state): State<AppState>,
    user: SignedIn,
    Query(query): Query<NewQuery>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("New item"))
}

/// `POST /items`: creates an item and redirects to it.
pub async fn create(
    State(state): State<AppState>,
    user: SignedIn,
    CsrfForm(form): CsrfForm<ItemForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("New item"))
}

/// `GET /items/{id}/edit`: the form for title, tags, due date and body.
pub async fn edit_form(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Edit item"))
}

/// `POST /items/{id}`: saves the edit form; 409 on a stale save, 422 on invalid input.
pub async fn update(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<ItemForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Edit item"))
}

/// `POST /items/{id}/move`: moves or reorders an item.
pub async fn move_item(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<MoveForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Move item"))
}

/// `POST /items/{id}/delete`: deletes an item.
pub async fn delete(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<DeleteForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Delete item"))
}

/// `POST /items/{id}/resources`: adds a link (WP-52).
pub async fn add_resource(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    CsrfForm(form): CsrfForm<ResourceForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Add link"))
}

/// `POST /items/{id}/resources/{rid}/archive`: archives a link on a blocking thread (WP-52).
pub async fn archive_resource(
    State(state): State<AppState>,
    user: SignedIn,
    Path((id, rid)): Path<(String, String)>,
    CsrfForm(form): CsrfForm<ArchiveForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented("Archive link"))
}
