//! Native label management and the generated pill stylesheet.

use crate::{
    AppState,
    auth::{CsrfForm, SignedIn},
    pages::{
        item, items,
        layout::{self, PageError},
    },
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use maud::{Html, html};
use noted_core::{
    Color, DocPath, Expect, Hash, Index, Ink, ItemFilter, ItemId, ItemRow, ItemSort, LabelDef,
    Problem, StoreError,
    config::StoreConfig,
    limits,
    ops::{self, OpError},
};
use serde::Deserialize;
use std::collections::BTreeMap;

/// Generates the label colour stylesheet.
pub fn label_css(config: &StoreConfig) -> String {
    let mut css = String::from(".label { background: var(--card); color: var(--fg); }\n");
    for (name, def) in &config.labels {
        if let Some(color) = def.color {
            let ink = match color.ink() {
                Ink::Black => "#000",
                Ink::White => "#fff",
            };
            css.push_str(&format!(
                ".label.l-{name} {{ background: {color}; color: {ink}; }}\n"
            ));
        }
    }
    css
}

/// Serves the authenticated stylesheet with a validator for its exact bytes.
pub async fn colors(
    State(state): State<AppState>,
    _user: SignedIn,
    headers: HeaderMap,
) -> Result<Response, PageError> {
    let (config, _) = state.blocking(|s, _| ops::load_config(s)).await?;
    let css = label_css(&config);
    let tag = format!("\"{}\"", Hash::of(css.as_bytes()));
    let cached = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .any(|s| s == "*" || s.strip_prefix("W/").unwrap_or(s) == tag);
    let headers = [
        (header::ETAG, tag.as_str()),
        (header::CACHE_CONTROL, "no-cache"),
        (header::CONTENT_TYPE, "text/css; charset=utf-8"),
    ];
    Ok(if cached {
        (StatusCode::NOT_MODIFIED, headers).into_response()
    } else {
        (headers, css).into_response()
    })
}

/// Submitted fields for a new definition.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct LabelForm {
    pub hash: String,
    pub name: String,
    pub color: String,
    pub description: String,
}
/// Submitted fields for definition, rename and delete actions.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct LabelEditForm {
    pub hash: String,
    pub action: String,
    pub name: String,
    pub color: String,
    pub description: String,
}
/// Submitted item labels and observed item version.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct LabelsForm {
    pub hash: String,
    pub add: Vec<String>,
    pub remove: Vec<String>,
    /// The ticked boxes of the picker; read with `was` and `new` (v1.3).
    pub label: Vec<String>,
    /// The labels that were ticked when the page was drawn.
    pub was: Vec<String>,
    /// One more label to add, or empty.
    pub new: String,
    pub next: String,
}

impl LabelsForm {
    /// The names to add and to remove: the v1.2 fields, then what the picker changed.
    fn changes(&self) -> Result<(Vec<String>, Vec<String>), OpError> {
        let mut add = self.add.clone();
        let mut remove = self.remove.clone();
        add.extend(self.label.iter().filter(|l| !self.was.contains(l)).cloned());
        remove.extend(self.was.iter().filter(|w| !self.label.contains(w)).cloned());
        if !self.new.is_empty() {
            add.push(self.new.clone());
        }
        let mut seen = std::collections::BTreeSet::new();
        add.retain(|name| seen.insert(name.clone()));
        let mut seen = std::collections::BTreeSet::new();
        remove.retain(|name| seen.insert(name.clone()));
        if let Some(both) = add.iter().find(|name| remove.contains(name)) {
            return Err(invalid(format!(
                "{both} cannot be added and removed together"
            )));
        }
        Ok((add, remove))
    }
}

impl LabelsForm {
    /// What the picker shows again after a refusal: the v1.2 fields become ticked and
    /// unticked boxes, so a retry posts the same difference. A label in `current` that the
    /// page did not show (another writer added it) is ticked and joins `was`, so the retry
    /// keeps it and the picture is right.
    fn typed(&self, current: &[String]) -> item::Typed {
        let mut label = self.label.clone();
        let mut was = self.was.clone();
        for name in &self.add {
            if !label.contains(name) {
                label.push(name.clone());
            }
        }
        for name in &self.remove {
            if !was.contains(name) {
                was.push(name.clone());
            }
        }
        for name in current {
            if !was.contains(name) {
                was.push(name.clone());
                if !label.contains(name) {
                    label.push(name.clone());
                }
            }
        }
        item::Typed::Labels {
            label,
            was,
            new: self.new.clone(),
        }
    }
}

fn invalid(message: impl ToString) -> OpError {
    OpError::Invalid(vec![Problem {
        key: "label".into(),
        message: message.to_string(),
    }])
}
fn version(s: &str) -> Result<Hash, OpError> {
    s.parse().map_err(|_| invalid("invalid version"))
}
fn definition(color: &str, description: &str) -> Result<LabelDef, OpError> {
    Ok(LabelDef {
        color: if color.is_empty() {
            None
        } else {
            Some(color.parse::<Color>().map_err(invalid)?)
        },
        description: (!description.is_empty()).then(|| description.to_owned()),
    })
}
fn rejection(error: OpError) -> Result<(StatusCode, String), PageError> {
    let status = match error {
        ref e if e.is_stale() => StatusCode::CONFLICT,
        OpError::Invalid(_) | OpError::LabelExists(_) => StatusCode::UNPROCESSABLE_ENTITY,
        OpError::UnknownLabel(_) => StatusCode::NOT_FOUND,
        OpError::NotFound(_) => return Err(PageError::NotFound),
        _ => return Err(error.into()),
    };
    Ok((status, error.to_string()))
}
fn page(state: &AppState, user: &SignedIn, title: &str, body: Html) -> Html {
    layout::page(
        &layout::Layout {
            editor: false,
            title,
            user: Some(user),
            tab: Some(layout::Tab::Labels),
            store: state.dashboard(),
        },
        body,
    )
}
fn fields(color: &str, description: &str, picker: bool) -> Html {
    html! {
        label { "Colour"
            @if picker && color.parse::<Color>().is_ok() {
                input type="color" name="color" value=(color);
            } @else {
                input name="color" value=(color) placeholder="#rrggbb (blank for neutral)";
            }
        }
        label { "Description"
            @if description.contains(['\r', '\n']) {
                textarea name="description" { "\n" (description) }
            } @else { input name="description" value=(description); }
        }
    }
}
fn quantity(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}
fn hidden(user: &SignedIn, hash: &str) -> Html {
    html! { (layout::csrf_field(user)) (layout::version_field(hash, None)) }
}
async fn list_page(
    state: &AppState,
    user: &SignedIn,
    draft: Option<&LabelForm>,
    error: Option<&str>,
) -> Result<Html, PageError> {
    let index = state.index().await?;
    let (config, hash) = state.blocking(|s, _| ops::load_config(s)).await?;
    let mut names: BTreeMap<_, _> = config
        .labels
        .keys()
        .chain(&config.board.columns)
        .map(|n| (n.clone(), (0, 0)))
        .collect();
    names.extend(
        index
            .labels()
            .into_iter()
            .map(|u| (u.name, (u.items, u.todos))),
    );
    let initial = LabelForm {
        hash: hash.to_string(),
        color: "#ededed".into(),
        ..Default::default()
    };
    let f = draft.unwrap_or(&initial);
    Ok(page(
        state,
        user,
        "Labels",
        html! {
            div.label-tools {
                (layout::pop(
                    html! { "New label" },
                    html! {
                        form.label-editor method="post" action="/labels" data-draft data-unsaved[draft.is_some()] {
                            h2 { "New label" }
                            @if let Some(reason) = error { p.errors role="alert" { (reason) } }
                            (hidden(user, &f.hash))
                            label { "Name" input name="name" value=(&f.name) required; }
                            (fields(&f.color, &f.description, true))
                            button.btn { "Define label" }
                        }
                    },
                    draft.is_some(),
                ))
            }
            div.table-scroll {
                table.rows.label-table {
                    thead { tr {
                        th scope="col" { "Label" }
                        th scope="col" { "Description" }
                        th scope="col" { "Colour" }
                        th scope="col" { "Items" }
                        th scope="col" { span.sr-only { "Edit" } }
                    } }
                    tbody {
                        @for (name, (items, todos)) in names {
                            @let def = config.labels.get(&name);
                            tr {
                                td {
                                    (layout::linked_label(&name, def))
                                    @if config.board.columns.contains(&name) { " " span.badge { "Board column" } }
                                }
                                td.label-description { @if let Some(desc) = def.and_then(|d| d.description.as_ref()) { (desc) } }
                                td { @if let Some(color) = def.and_then(|d| d.color) { code { (color.to_string()) } } @else { span.page-muted { "neutral" } } }
                                td { a href={"/items?label=" (name)} { (quantity(items, "item")) " · " (quantity(todos, "todo")) } }
                                td { a.btn.secondary href={"/labels/" (name)} { "Edit" span.sr-only { " " (name) } } }
                            }
                        }
                    }
                }
            }
        },
    ))
}
/// Lists definitions, carriers and board columns.
pub async fn list(State(state): State<AppState>, user: SignedIn) -> Result<Response, PageError> {
    Ok(list_page(&state, &user, None, None).await?.into_response())
}
/// Creates a definition against the displayed marker.
pub async fn define(
    State(state): State<AppState>,
    user: SignedIn,
    CsrfForm(f): CsrfForm<LabelForm>,
) -> Result<Response, PageError> {
    let actor = user.actor.clone();
    let (f, result) = state
        .blocking(move |s, _| {
            let result = (|| {
                let shown = version(&f.hash)?;
                let (config, current) = ops::load_config(s)?;
                if current != shown {
                    return Err(StoreError::Stale {
                        path: DocPath::config(),
                        current: Some(current),
                    }
                    .into());
                }
                if config.labels.contains_key(&f.name) {
                    return Err(OpError::LabelExists(f.name.clone()));
                }
                ops::define_label(
                    s,
                    &f.name,
                    definition(&f.color, &f.description)?,
                    Expect::Hash(shown),
                    &actor,
                )
            })();
            (f, result)
        })
        .await;
    match result {
        Ok(_) => Ok(Redirect::to(&format!("/labels/{}", f.name)).into_response()),
        Err(e) => {
            let (status, reason) = rejection(e)?;
            Ok((
                status,
                list_page(&state, &user, Some(&f), Some(&reason)).await?,
            )
                .into_response())
        }
    }
}
fn known(config: &StoreConfig, index: &Index, name: &str) -> bool {
    config.labels.contains_key(name)
        || config.board.columns.iter().any(|s| s == name)
        || !index.labelled(name).is_empty()
}
async fn detail(
    state: &AppState,
    user: &SignedIn,
    name: &str,
    draft: Option<&LabelEditForm>,
    reason: Option<&str>,
) -> Result<Html, PageError> {
    let index = state.index().await?;
    let (config, hash) = state.blocking(|s, _| ops::load_config(s)).await?;
    let exists = known(&config, &index, name);
    if !noted_core::item::is_tag(name) || (draft.is_none() && !exists) {
        return Err(PageError::NotFound);
    }
    let def = config.labels.get(name);
    let ids = index.labelled(name);
    let column = config.board.columns.iter().any(|c| c == name);
    let count = ids.len();
    let desc = def
        .and_then(|d| d.description.as_deref())
        .unwrap_or_default();
    let color = def
        .and_then(|d| d.color)
        .map(|c| c.to_string())
        .unwrap_or_default();
    let path = format!("/labels/{name}");
    let filter = ItemFilter {
        labels: vec![name.to_owned()],
        sort: ItemSort::Title,
        ..ItemFilter::default()
    };
    let carried = index.items(&filter, layout::today(), limits::MAX_ITEM_ROWS);
    let rows: Vec<&ItemRow> = carried
        .rows
        .iter()
        .filter(|r| !r.lost)
        .chain(carried.rows.iter().filter(|r| r.lost))
        .collect();
    let hash = hash.to_string();
    Ok(page(
        state,
        user,
        name,
        html! {
            div.label-detail {
            div.label-forms {
            p { (layout::label_pill(name, def, None)) " " (desc) @if column { " " span.badge { "Board column" } } }
            @if let Some(reason) = reason { p.errors role="alert" { (reason) } }
            @for action in ["save", "rename", "delete"].into_iter().filter(|action| exists || draft.is_some_and(|f| f.action == *action)) {
                @let d = draft.filter(|f| f.action == action);
                @let form = html! {
                    form.label-editor method="post" action=(&path) data-draft data-unsaved[d.is_some()] {
                        (hidden(user, d.map_or(&hash, |f| &f.hash)))
                        @match action {
                            "save" => {
                                (fields(d.map_or(&color, |f| &f.color), d.map_or(desc, |f| &f.description), false))
                                button.btn name="action" value="save" { @if def.is_some() { "Save" } @else { "Define" } }
                            }
                            "rename" => {
                                p { "Renames it in " (quantity(count, "item")) @if column { " and on the board" } }
                                label { "New name" input name="name" value=(d.map_or(name, |f| &f.name)) required; }
                                button.btn name="action" value="rename" { "Rename" }
                            }
                            _ => {
                                p { "Removes it from " (quantity(count, "item")) @if column { " and from the board" } "; the items stay" }
                                button.btn.danger name="action" value="delete" { "Delete" }
                            }
                        }
                    }
                };
                @if action == "save" { section.card { (form) } }
                @else { details.card open[d.is_some()] { summary { @if action == "rename" { "Rename" } @else { "Delete" } } (form) } }
            }
            nav.page-actions aria-label="Filtered views" {
                a.btn.secondary href="/items" { "Back to Items" }
                a.btn.secondary href={"/items?label=" (name)} { "Open in Items" }
                a.btn.secondary href={"/board?tag=" (name)} { "Board" }
            }
            }
            section.label-carriers aria-label="Items with this label" {
                h2 { "Items (" (carried.matches) ")" }
                div data-live="items" {
                    p.items-count role="status" {
                        (carried.matches) " of " (carried.total) " items"
                        @if carried.truncated { " · first " (limits::MAX_ITEM_ROWS) "; Open in Items to narrow it further" }
                    }
                    @if carried.rows.is_empty() {
                        p.msgbox { "No item carries this label" }
                    } @else {
                        div.tree-browser.card.items-list aria-label="Items" {
                            (items::flat_rows(&index, user, &config, &path, layout::today(), &rows))
                        }
                    }
                }
            }
            }
        },
    ))
}
/// Shows a label and its current carriers.
pub async fn show(
    State(state): State<AppState>,
    user: SignedIn,
    Path(name): Path<String>,
) -> Result<Response, PageError> {
    Ok(detail(&state, &user, &name, None, None)
        .await?
        .into_response())
}
/// Updates a definition or applies a bulk label edit.
pub async fn edit(
    State(state): State<AppState>,
    user: SignedIn,
    Path(name): Path<String>,
    CsrfForm(f): CsrfForm<LabelEditForm>,
) -> Result<Response, PageError> {
    let actor = user.actor.clone();
    let index = state.index().await?;
    let (f, name, result) = state
        .blocking(move |s, _| {
            let result = (|| {
                let shown = version(&f.hash)?;
                match f.action.as_str() {
                    "rename" => {
                        ops::rename_label(s, &name, &f.name, &shown, &actor)?;
                        Ok(format!("/labels/{}", f.name))
                    }
                    "delete" => {
                        ops::delete_label(s, &name, &shown, &actor)?;
                        Ok("/labels".into())
                    }
                    "save" => {
                        let (config, current) = ops::load_config(s)?;
                        if current != shown {
                            return Err(StoreError::Stale {
                                path: DocPath::config(),
                                current: Some(current),
                            }
                            .into());
                        }
                        if !known(&config, &index, &name) {
                            return Err(OpError::UnknownLabel(name.clone()));
                        }
                        ops::define_label(
                            s,
                            &name,
                            definition(&f.color, &f.description)?,
                            Expect::Hash(shown),
                            &actor,
                        )?;
                        Ok(format!("/labels/{name}"))
                    }
                    _ => Err(invalid("unknown action")),
                }
            })();
            (f, name, result)
        })
        .await;
    match result {
        Ok(path) => Ok(Redirect::to(&path).into_response()),
        Err(e) => {
            let (status, reason) = rejection(e)?;
            Ok((
                status,
                detail(&state, &user, &name, Some(&f), Some(&reason)).await?,
            )
                .into_response())
        }
    }
}
/// Adds and removes labels at the item's observed version.
pub async fn set_labels(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    CsrfForm(f): CsrfForm<LabelsForm>,
) -> Result<Response, PageError> {
    let id: ItemId = raw.parse().map_err(|_| PageError::NotFound)?;
    let actor = user.actor.clone();
    let next = if f.next.is_empty() {
        format!("/items/{id}")
    } else {
        f.next.clone()
    };
    if !next.starts_with('/')
        || next.starts_with("//")
        || next.contains('\\')
        || !next.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(PageError::BadRequest("invalid return path".into()));
    }
    let (f, result, current) = state
        .blocking(move |s, _| {
            let result = version(&f.hash).and_then(|h| {
                let (add, remove) = f.changes()?;
                // Nothing is asked for: no write, so no new `updated` and no `seq`; a stale
                // `hash` is no conflict, because the page asks for nothing that could clash.
                if add.is_empty() && remove.is_empty() {
                    return Ok(());
                }
                ops::set_labels(s, &id, &add, &remove, Expect::Hash(h), &actor).map(|_| ())
            });
            let current = match &result {
                Ok(()) => Vec::new(),
                Err(_) => ops::load_item(s, &id)
                    .map(|(item, _)| item.tags)
                    .unwrap_or_default(),
            };
            (f, result, current)
        })
        .await;
    match result {
        Ok(()) => Ok(Redirect::to(&next).into_response()),
        Err(e) => {
            let (status, reason) = rejection(e)?;
            let draft = item::Draft {
                status,
                reason,
                hash: Some(f.hash.clone()),
                typed: f.typed(&current),
            };
            item::render_item(state, user, id, Default::default(), status, Some(draft)).await
        }
    }
}
