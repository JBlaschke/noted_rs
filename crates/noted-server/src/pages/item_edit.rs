//! The edit form, the editor page, the create page and `save_edit` of an item (§10.2),
//! moved here from `item.rs` unchanged (WP-131).

use super::item::{
    Issue, current_version, expected, id, load, page, parent, parent_select, redirect, unavailable,
};
use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::layout::{self, PageError, escape_nuls, lf};
use crate::render::{RenderCtx, render_markdown};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use maud::{Html, html};
use noted_core::{
    Expect, Hash, Index, Item, ItemId, Kind, Store,
    ops::{self, Placement},
};
use serde::Deserialize;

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
    /// Preview the body without saving.
    #[serde(default)]
    pub intent: String,
    /// Return an inline creation to its parent.
    #[serde(default)]
    pub child: bool,
    /// Edit only: the hash of the item the form was made from.
    #[serde(default)]
    pub hash: Option<String>,
    /// The id of the parent; empty is the root. On a create it is where the item goes, on an
    /// edit the item's new parent (absent, or its own, is no move).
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
    /// The Due form's Clear button: the due date is removed whatever `due` holds.
    #[serde(default)]
    pub clear: Option<String>,
    /// The Markdown body.
    #[serde(default)]
    pub body: String,
    /// The textarea uses visible escapes for NUL and backslash.
    #[serde(default)]
    pub escaped_body: bool,
}

fn edit_values(item: &Item, hash: Hash) -> ItemForm {
    let escaped_body = item.body.contains('\0');
    ItemForm {
        title: item.title.clone(),
        body: if escaped_body {
            escape_nuls(&item.body)
        } else {
            item.body.clone()
        },
        escaped_body,
        tags: item.tags.join(", "),
        due: item
            .todo
            .as_ref()
            .and_then(|t| t.due)
            .map(|d| d.to_string())
            .unwrap_or_default(),
        hash: Some(hash.to_string()),
        parent: Some(item.parent.map(|p| p.to_string()).unwrap_or_default()),
        ..Default::default()
    }
}
fn draft_fields(form: &ItemForm, show_due: bool) -> Html {
    html! {
        label { "Title" input name="title" value=(&form.title) required; }
        label { "Labels" input name="tags" value=(&form.tags); }
        @if show_due || !form.due.is_empty() {
            label { "Due date" input type="date" name="due" value=(&form.due); }
            @if !form.due.is_empty() && form.due.parse::<jiff::civil::Date>().is_err() { p.errors { "Submitted date: " (&form.due) } }
        }
        @if form.escaped_body || form.body.contains('\0') { input type="hidden" name="escaped_body" value="true"; span { (r"Use \0 for NUL and \\ for a backslash.") } }
    }
}

pub(super) fn field_text(value: &str, escaped: bool) -> (String, bool) {
    if escaped {
        (value.replace('\0', r"\0"), true)
    } else if value.contains('\0') {
        (escape_nuls(value), true)
    } else {
        (value.to_owned(), false)
    }
}

pub(super) struct WorkflowOptions {
    pub(super) templates: Vec<(String, noted_core::Workflow)>,
    pub(super) config: noted_core::config::StoreConfig,
}
impl WorkflowOptions {
    pub(super) fn load(store: &Store) -> Result<Self, PageError> {
        Ok(Self {
            templates: ops::list_workflows(store)?,
            config: store.config()?,
        })
    }
    pub(super) fn select(&self, selected: Option<&str>) -> Html {
        let value = selected.unwrap_or("");
        let default_slug = self.config.todo.default_workflow.as_str();
        let default = self
            .templates
            .iter()
            .find(|(slug, _)| slug == default_slug)
            .map_or(default_slug, |(_, w)| w.name.as_str());
        html! { label { "Workflow" select name="workflow" { option value="" selected[value.is_empty()] { "Default (" (default) ")" }
            @for (slug,w) in &self.templates { option value=(slug) selected[slug==value] { (&w.name) } }
            @if !value.is_empty() && !self.templates.iter().any(|(slug,_)|slug==value) { option value=(value) selected { (value) } }
        } } }
    }
}
/// The name of the workflow a todo runs: its own, else the store's default.
fn workflow_name(options: &WorkflowOptions, slug: Option<&str>) -> String {
    let slug = slug.unwrap_or(options.config.todo.default_workflow.as_str());
    options
        .templates
        .iter()
        .find(|(known, _)| known == slug)
        .map_or_else(|| slug.to_owned(), |(_, w)| w.name.clone())
}

/// One parent that an item can be placed under: the value, the depth in the tree, the title
/// and whether it is the present one.
type ParentChoice = (String, usize, String, bool);

/// The parents an item can be placed under, as the Parent `<select>` lists them.
fn parent_choices(index: &Index, selected: &str, exclude: Option<ItemId>) -> Vec<ParentChoice> {
    let selected_id: Option<ItemId> = selected.parse().ok();
    let mut pending: Vec<_> = index
        .roots()
        .iter()
        .chain(index.lost())
        .rev()
        .map(|id| (id, 0usize))
        .collect();
    let mut choices = vec![(String::new(), 0, "Root".to_owned(), selected.is_empty())];
    let mut listed = false;
    while let Some((id, depth)) = pending.pop() {
        if Some(*id) == exclude {
            continue;
        }
        if let Some(entry) = index.get(id) {
            listed |= Some(entry.id) == selected_id;
            choices.push((
                entry.id.to_string(),
                depth.min(16),
                entry.title.clone(),
                Some(entry.id) == selected_id,
            ));
        }
        pending.extend(index.children(id).iter().rev().map(|id| (id, depth + 1)));
    }
    if !selected.is_empty() && !listed {
        choices.insert(
            1,
            (
                selected.to_owned(),
                0,
                "Unavailable parent".to_owned(),
                true,
            ),
        );
    }
    choices
}

/// The title of a parent for a sentence, or what stands in for one that the index lacks.
fn parent_title(index: &Index, parent: ItemId) -> String {
    index
        .get(&parent)
        .map_or_else(|| "Unavailable parent".to_owned(), |e| e.title.clone())
}

/// What "Current version" lists beyond title, labels, due date and body: where the item is now,
/// and the labels and due date that the draft holds but the stored item no longer has.
fn stale_lines(index: &Index, item: &Item, form: &ItemForm) -> Html {
    let due = item.todo.as_ref().and_then(|t| t.due);
    html! {
        dt { "Parent" }
        dd {
            @if let Some(id) = item.parent { (parent_title(index, id)) " " code { (id) } } @else { "top level" }
        }
        @if item.tags.is_empty() && !tags(&form.tags).is_empty() { dt { "Tags" } dd { "none" } }
        @if due.is_none() && !form.due.is_empty() { dt { "Due" } dd { "none" } }
    }
}

/// The parent that a draft chose, as a read-only line: title and id, `top level`, or the text
/// that was posted when it is no id. `None` where the draft carries no parent field at all.
fn chosen_parent(index: &Index, form: &ItemForm) -> Option<String> {
    let posted = form.parent.as_deref()?;
    Some(match parent(posted) {
        Ok(None) => "top level".to_owned(),
        Ok(Some(id)) => format!("{} ({id})", parent_title(index, id)),
        Err(_) => posted.to_owned(),
    })
}

/// On a stale save whose draft asks for another parent than the stored one: where the item is
/// now and what saving does, so that the parent that stays selected is not applied unseen.
fn parent_note(index: &Index, item: &Item, form: &ItemForm) -> Option<String> {
    let wanted = parent(form.parent.as_deref()?)
        .ok()
        .filter(|w| *w != item.parent)?;
    let now = |id: ItemId| format!("under “{}”", parent_title(index, id));
    Some(format!(
        "This item is now {}. Saving will move it {}.",
        item.parent
            .map_or_else(|| "at the top level".to_owned(), now),
        wanted.map_or_else(|| "to the top level".to_owned(), now),
    ))
}

/// The pop-over of a picker in the details column: script-only, so it is `hidden` until
/// `editor-glue.js` shows it, and its summary then shows the value of the field the picker
/// fills, with the pencil after it. The Cancel link closes the panel and puts back what it changed.
fn pick_pop(what: &str, picker: Html, cancel: &str) -> Html {
    html! {
        div hidden {
            (layout::pop(
                html! { span aria-hidden="true" { "✎" } span.sr-only { (what) } },
                html! {
                    (picker)
                    (layout::button_row(vec![html! { a.btn.secondary data-cancel href=(cancel) { "Cancel" } }]))
                },
                false,
            ))
        }
    }
}

/// The path of titles above a new item, ending in "New item".
fn new_crumbs(index: &Index, parent: &str) -> Html {
    let parent = parent
        .parse::<ItemId>()
        .ok()
        .filter(|id| index.get(id).is_some());
    html! { nav.breadcrumb aria-label="Breadcrumb" { a href="/items" { "Items" }
        @if let Some(id) = parent {
            @for above in index.ancestors(&id).iter().chain([&id]).filter_map(|id| index.get(id)) {
                " " span aria-hidden="true" { "/" } " " a href={"/items/" (above.id)} { (&above.title) }
            }
        }
        " " span aria-hidden="true" { "/" } " " span aria-current="page" { "New item" }
    } }
}

/// The details column of the editor page: the form's single-line fields in the order of the item
/// page's side column. Kind and Workflow are controls only where an item is created.
fn details(
    form: &ItemForm,
    current: Option<(&Item, Hash)>,
    index: &Index,
    workflows: &WorkflowOptions,
    parent: &str,
    parent_note: Option<&str>,
    cancel: &str,
) -> Html {
    let kind = form.kind.as_deref().unwrap_or("note");
    let todo = current.map_or(kind == "todo", |(i, _)| i.kind == Kind::Todo);
    let typed = tags(&form.tags);
    let mut names: std::collections::BTreeSet<String> =
        index.labels().into_iter().map(|l| l.name).collect();
    names.extend(workflows.config.labels.keys().cloned());
    names.extend(typed.iter().cloned());
    let label_options: Vec<_> = names
        .iter()
        .map(|name| layout::PickOption {
            value: name,
            label: layout::label_pill(name, workflows.config.labels.get(name), None),
            picked: typed.contains(name),
        })
        .collect();
    let parents = parent_choices(index, parent, current.map(|(i, _)| i.id));
    // The indent is decoration (`aria-hidden`): the summary shows the row without it.
    let parent_options: Vec<_> = parents
        .iter()
        .map(|(value, depth, title, picked)| layout::PickOption {
            value,
            label: html! {
                @if *depth > 0 { span aria-hidden="true" { ("— ".repeat(*depth)) } }
                (title)
            },
            picked: *picked,
        })
        .collect();
    // The checked radio comes last: a reader that takes the last value of a name (the tests'
    // harness) then reads the kind the page shows, and the stylesheet puts Note before Todo.
    let kinds = if kind == "todo" {
        [("note", "Note"), ("todo", "Todo")]
    } else {
        [("todo", "Todo"), ("note", "Note")]
    };
    html! {
        label { "Title" input name="title" value=(&form.title) required; }
        @if let Some((item, _)) = current {
            (layout::side_row("Kind", html! { (if todo { "Todo" } else { "Note" }) }, None))
            @if let Some(todo) = &item.todo {
                (layout::side_row("Workflow", html! { (workflow_name(workflows, todo.workflow.as_deref())) }, None))
            }
        } @else {
            fieldset.editor-kind {
                legend { "Kind" }
                @for (value, text) in kinds {
                    label.pick-option { input type="radio" name="kind" value=(value) checked[kind == value]; (text) }
                }
                @if !matches!(kind, "note" | "todo") {
                    label.pick-option { input type="radio" name="kind" value=(kind) checked; (kind) }
                }
            }
            @if todo || form.workflow.as_deref().is_some_and(|v| !v.is_empty()) {
                (workflows.select(form.workflow.as_deref()))
            }
        }
        div.editor-row {
            label { "Labels" input name="tags" value=(&form.tags); }
            (pick_pop("Choose labels", layout::picker("tags", &label_options, true, layout::PickKind::Into), cancel))
        }
        @if todo || !form.due.is_empty() {
            label { "Due" input type="date" name="due" value=(&form.due); }
            @if !form.due.is_empty() && form.due.parse::<jiff::civil::Date>().is_err() { p.errors { "Submitted date: " (&form.due) } }
        }
        div.editor-row {
            label { "Parent" (parent_select(index, parent, current.map(|(i, _)| i.id))) }
            (pick_pop("Choose parent", layout::picker("parent", &parent_options, false, layout::PickKind::Into), cancel))
        }
        @if let Some(note) = parent_note { p.editor-hint { (note) } }
        @if form.escaped_body || form.body.contains('\0') {
            input type="hidden" name="escaped_body" value="true";
            p.editor-hint { (r"Use \0 for NUL and \\ for a backslash.") }
        }
    }
}

fn editor(
    form: &ItemForm,
    current: Option<(&Item, Hash)>,
    user: &SignedIn,
    index: &Index,
    workflows: &WorkflowOptions,
    issue: Option<&Issue>,
) -> Html {
    let target = current.map_or_else(|| "/items".into(), |(i, _)| format!("/items/{}", i.id));
    let own_parent = current.map(|(i, _)| i.parent.map(|p| p.to_string()).unwrap_or_default());
    let parent = form
        .parent
        .as_deref()
        .or(own_parent.as_deref())
        .unwrap_or_default();
    let cancel = current
        .map(|(i, _)| i.id)
        .or_else(|| parent.parse().ok())
        .map_or_else(|| "/items".to_string(), |id| format!("/items/{id}"));
    let version = current.map(|(_, hash)| {
        if issue.is_some_and(|i| i.0 == StatusCode::CONFLICT) {
            hash.to_string()
        } else {
            form.hash.clone().unwrap_or_default()
        }
    });
    let unsaved = issue.is_some() || !form.intent.is_empty();
    let note = issue
        .filter(|i| i.0 == StatusCode::CONFLICT)
        .zip(current)
        .and_then(|(_, (item, _))| parent_note(index, item, form));
    let crumbs = match current {
        Some((item, _)) => layout::breadcrumb(index, &item.id, &item.title),
        None => new_crumbs(index, parent),
    };
    let save = if issue.is_some_and(|i| i.0 == StatusCode::CONFLICT) {
        "Apply to current version"
    } else {
        "Save"
    };
    // The kind's radios cannot carry `data-kind-options` (`core.js` listens on one control):
    // the script of this page submits `configure` itself when the kind changes.
    html! {
        @if let Some(issue) = issue {
            p role="alert" { (&issue.1) }
            @if issue.0 == StatusCode::CONFLICT && let Some((item, _)) = current {
                (current_version(item, stale_lines(index, item, form)))
                h2 { "Submitted draft" }
            }
        }
        form.item-editor.editor-page.card data-draft data-unsaved[unsaved] action=(target) method="post" {
            (layout::csrf_field(user))
            @if let Some(version) = version { (layout::version_field(&version, None)) }
            @if current.is_none() && form.child { input type="hidden" name="child" value="true"; }
            div.editor-bar {
                (crumbs)
                span.editor-unsaved role="status" hidden[!unsaved] { "● unsaved" }
                div role="group" aria-label="Editor settings" {}
                (layout::button_row(vec![
                    html! { button type="submit" { (save) } },
                    html! { a.btn.secondary data-cancel href=(cancel) { "Cancel" } },
                    html! { button.secondary type="submit" name="intent" value="preview" formnovalidate { "Preview" } },
                    html! { @if current.is_none() { button.secondary type="submit" name="intent" value="configure" formnovalidate { "Update kind options" } } },
                ]))
            }
            div.editor-grid {
                div.editor-details id="editor-details" role="group" aria-label="Details" {
                    p.editor-head hidden { "Details" }
                    div.editor-details-body { (details(form, current, index, workflows, parent, note.as_deref(), &cancel)) }
                }
                (layout::editor_field(&layout::EditorField { name:"body", label:"Markdown body", value:&field_text(&form.body,form.escaped_body).0, rows:16, preview:true, item:current.map(|(i,_)| &i.id) }))
                @if form.intent == "preview" && let Ok(body) = submitted_body(form) {
                    section.card.markdown.editor-draft { h2.editor-head { "Preview" }
                        (Html::from_already_escaped(render_markdown(&body, &RenderCtx{budget:&std::cell::RefCell::new(crate::render::page_budget()),index,resources:current.map_or(&[],|(item,_)|item.resources.as_slice())})))
                    }
                }
            }
        }
    }
}
/// Display a new item form.
pub async fn new_form(
    State(state): State<AppState>,
    user: SignedIn,
    Query(q): Query<NewQuery>,
) -> Result<Response, PageError> {
    let index = state.index().await?;
    let workflows = state.blocking(|s, _| WorkflowOptions::load(s)).await?;
    let form = ItemForm {
        parent: q.parent,
        kind: q.kind,
        ..Default::default()
    };
    Ok(page(
        true,
        layout::Tab::Add,
        "New item",
        &user,
        state.dashboard(),
        StatusCode::OK,
        editor(&form, None, &user, &index, &workflows, None),
    ))
}
/// Display the edit form for the current version.
pub async fn edit_form(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let (item, hash, workflows) = state
        .blocking(move |s, _| {
            let (item, hash) = load(s, id)?;
            Ok::<_, PageError>((item, hash, WorkflowOptions::load(s)?))
        })
        .await?;
    Ok(page(
        true,
        layout::Tab::Items,
        "Edit item",
        &user,
        state.dashboard(),
        StatusCode::OK,
        editor(
            &edit_values(&item, hash),
            Some((&item, hash)),
            &user,
            &*state.index().await?,
            &workflows,
            None,
        ),
    ))
}
fn tags(s: &str) -> Vec<String> {
    s.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}
fn submitted_body(form: &ItemForm) -> Result<String, Issue> {
    layout::submitted_text(&form.body, form.escaped_body).map_err(Issue::invalid)
}
fn parse_due(raw: &str) -> Result<jiff::civil::Date, Issue> {
    raw.parse()
        .map_err(|_| Issue::invalid(format!("due date: {raw} is not a date (use YYYY-MM-DD)")))
}

pub(super) fn due_form(
    user: &SignedIn,
    id: ItemId,
    version: &str,
    due: &str,
    issue: Option<&Issue>,
) -> Html {
    html! {
        form method="post" action={"/items/" (id)} data-draft[issue.is_some()] data-unsaved[issue.is_some()] {
            (layout::csrf_field(user)) (layout::version_field(version, None))
            input type="hidden" name="intent" value="due";
            @if let Some(issue) = issue { p.errors role="alert" { (&issue.1) } }
            label { "Due date" input type="date" name="due" value=(due); }
            @if !due.is_empty() && parse_due(due).is_err() { p.errors { "Submitted date: " (due) } }
            (layout::button_row(vec![
                html! { button { @if issue.is_some_and(|i| i.0 == StatusCode::CONFLICT) { "Apply to current version" } @else { "Save" } } },
                html! { button.secondary name="clear" value="1" { "Clear" } },
                html! { a.btn.secondary data-cancel href={"/items/" (id)} { "Cancel" } },
            ]))
        }
    }
}
fn new_item(form: &ItemForm) -> Result<ops::NewItem, Issue> {
    single_line(form)?;
    if form.kind.as_deref().unwrap_or("note") == "note"
        && (!form.due.is_empty() || form.workflow.as_deref().is_some_and(|s| !s.is_empty()))
    {
        return Err(Issue::invalid("only a todo has a due date or workflow"));
    }
    Ok(ops::NewItem {
        title: form.title.clone(),
        tags: tags(&form.tags),
        body: submitted_body(form)?,
        kind: match form.kind.as_deref().unwrap_or("note") {
            "note" => Kind::Note,
            "todo" => Kind::Todo,
            _ => return Err(Issue::invalid("invalid kind")),
        },
        place: Placement::Last(parent(form.parent.as_deref().unwrap_or(""))?),
        workflow: form.workflow.clone().filter(|s| !s.is_empty()),
        due: if form.due.is_empty() {
            None
        } else {
            Some(parse_due(&form.due)?)
        },
        ..Default::default()
    })
}
/// Create an item and redirect to its page.
pub async fn create(
    State(state): State<AppState>,
    user: SignedIn,
    CsrfForm(form): CsrfForm<ItemForm>,
) -> Result<Response, PageError> {
    let dashboard = state.dashboard();
    state
        .blocking(move |s, index| {
            if matches!(form.intent.as_str(), "preview" | "configure") {
                let issue = submitted_body(&form).err();
                return Ok(page(
                    true,
                    layout::Tab::Add,
                    "New item",
                    &user,
                    dashboard,
                    issue.as_ref().map_or(StatusCode::OK, |i| i.0),
                    editor(
                        &form,
                        None,
                        &user,
                        index,
                        &WorkflowOptions::load(s)?,
                        issue.as_ref(),
                    ),
                ));
            }
            let issue = match new_item(&form) {
                Ok(new) => match ops::create_item(s, index, new, &user.actor) {
                    Ok((id, _)) => {
                        return Ok(redirect(if form.child {
                            form.parent
                                .as_deref()
                                .and_then(|p| p.parse().ok())
                                .unwrap_or(id)
                        } else {
                            id
                        }));
                    }
                    Err(e) => Issue::op(e)?,
                },
                Err(e) => e,
            };
            Ok(page(
                true,
                layout::Tab::Add,
                "New item",
                &user,
                dashboard,
                issue.0,
                editor(
                    &form,
                    None,
                    &user,
                    index,
                    &WorkflowOptions::load(s)?,
                    Some(&issue),
                ),
            ))
        })
        .await
}
fn patch(form: &ItemForm, item: &Item) -> Result<ops::ItemPatch, Issue> {
    if form.intent == "due" {
        if item.todo.is_none() {
            return Err(Issue::invalid("only a todo has a due date"));
        }
        let date = if form.due.is_empty() || form.clear.is_some() {
            None
        } else {
            Some(parse_due(&form.due)?)
        };
        return Ok(ops::ItemPatch {
            due: Some(date),
            ..Default::default()
        });
    }
    let body = submitted_body(form)?;
    Ok(ops::ItemPatch {
        title: Some(form.title.clone()),
        tags: (form.tags != item.tags.join(", ")).then(|| tags(&form.tags)),
        body: (lf(&item.body) != body).then_some(body),
        due: if form.due.is_empty() {
            (item.kind == Kind::Todo).then_some(None)
        } else {
            Some(Some(parse_due(&form.due)?))
        },
    })
}
/// The values of the details column are single lines: a line break or NUL in one is refused
/// before anything is written.
fn single_line(form: &ItemForm) -> Result<(), Issue> {
    let fields = [
        ("title", form.title.as_str()),
        ("labels", form.tags.as_str()),
        ("due date", form.due.as_str()),
        ("parent", form.parent.as_deref().unwrap_or_default()),
    ];
    match fields
        .into_iter()
        .find(|(_, value)| value.contains(['\r', '\n', '\0']))
    {
        Some((name, _)) => Err(Issue::invalid(format!(
            "{name} must be one line without NUL"
        ))),
        None => Ok(()),
    }
}

/// The parent a save asks for, when it is not the item's own (an empty value is the root).
fn moved_to(form: &ItemForm, item: &Item) -> Result<Option<Option<ItemId>>, Issue> {
    let Some(raw) = form.parent.as_deref().filter(|_| form.intent != "due") else {
        return Ok(None);
    };
    let wanted = parent(raw)?;
    Ok((wanted != item.parent).then_some(wanted))
}

/// The stored item with `patch` applied, as `ops::update_item` applies it.
fn apply(item: &Item, patch: ops::ItemPatch) -> Result<Item, Issue> {
    let mut edited = item.clone();
    if let Some(due) = patch.due {
        edited
            .todo
            .as_mut()
            .ok_or_else(|| Issue::invalid("only a todo has a due date"))?
            .due = due;
    }
    if let Some(title) = patch.title {
        edited.title = title;
    }
    if let Some(tags) = patch.tags {
        edited.tags = tags;
    }
    if let Some(body) = patch.body {
        edited.body = body;
    }
    Ok(edited)
}

/// The one write of an edit: `update_item` when the parent stays, else one `save_edited_item`.
/// `None` is a save; `Some` is the refusal to show.
fn write_edit(
    s: &Store,
    id: ItemId,
    item: &Item,
    patch: ops::ItemPatch,
    moved: Option<Option<ItemId>>,
    hash: Hash,
    actor: &str,
) -> Result<Option<Issue>, PageError> {
    let written = match moved {
        None => ops::update_item(s, &id, patch, Expect::Hash(hash), actor).map(drop),
        Some(wanted) => {
            let mut edited = match apply(item, patch) {
                Ok(edited) => edited,
                Err(issue) => return Ok(Some(issue)),
            };
            edited.parent = wanted;
            ops::save_edited_item(s, &id, &edited.to_bytes(), hash, actor).map(drop)
        }
    };
    match written {
        Ok(()) => Ok(None),
        Err(e) => Issue::op(e).map(Some),
    }
}

fn save_edit(
    s: &Store,
    index: &Index,
    id: ItemId,
    form: &ItemForm,
    user: &SignedIn,
    dashboard: layout::Dashboard,
) -> Result<Response, PageError> {
    let (item, hash) = load(s, id)?;
    if form.intent == "preview" {
        let issue = submitted_body(form).err();
        return Ok(page(
            true,
            layout::Tab::Items,
            "Edit item",
            user,
            dashboard,
            issue.as_ref().map_or(StatusCode::OK, |i| i.0),
            editor(
                form,
                Some((&item, hash)),
                user,
                index,
                &WorkflowOptions::load(s)?,
                issue.as_ref(),
            ),
        ));
    }
    let attribute_draft;
    let form = if form.intent == "attributes" {
        attribute_draft = ItemForm {
            tags: form.tags.clone(),
            due: form.due.clone(),
            hash: form.hash.clone(),
            ..edit_values(&item, hash)
        };
        &attribute_draft
    } else {
        form
    };
    let checked = expected(&form.hash, hash).and_then(|h| {
        single_line(form)?;
        Ok((h, patch(form, &item)?, moved_to(form, &item)?))
    });
    let issue = match checked {
        Ok((hash, patch, moved)) => {
            match write_edit(s, id, &item, patch, moved, hash, &user.actor)? {
                None => return Ok(redirect(id)),
                Some(issue) => issue,
            }
        }
        Err(e) => e,
    };
    let (item, hash) = load(s, id)?;
    if form.intent == "due" {
        let draft = super::item::Draft {
            status: issue.0,
            reason: issue.1,
            hash: form.hash.clone(),
            typed: super::item::Typed::Due(if form.clear.is_some() {
                String::new()
            } else {
                form.due.clone()
            }),
        };
        return super::item::item_response(
            s,
            index,
            user,
            dashboard,
            id,
            &Default::default(),
            draft.status,
            Some(&draft),
        );
    }
    Ok(page(
        true,
        layout::Tab::Items,
        "Edit item",
        user,
        dashboard,
        issue.0,
        editor(
            form,
            Some((&item, hash)),
            user,
            index,
            &WorkflowOptions::load(s)?,
            Some(&issue),
        ),
    ))
}

/// Save an edit with its original version precondition.
pub async fn update(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    CsrfForm(form): CsrfForm<ItemForm>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let dashboard = state.dashboard();
    state
        .blocking(move |s, index| {
            match save_edit(s,index, id, &form, &user, dashboard.clone()) {
                Err(e) if unavailable(&e) && form.hash.as_deref().is_some_and(|h| h.parse::<Hash>().is_ok()) => {
                    Ok(page(false, layout::Tab::Items, "Edit item", &user, dashboard, StatusCode::CONFLICT, html! {
                        p role="alert" { "This item no longer exists or cannot be read. Copy your draft below to recover it." }
                        a.btn.secondary href="/items" { "Back to Items" }
                        fieldset { legend { "Submitted draft" }
                            input type="hidden" name="hash" value=[form.hash.as_deref()];
                            (draft_fields(&form, true))
                            @if let Some(chosen) = chosen_parent(index, &form) { label { "Parent" input readonly value=(chosen); } }
                            label { "Markdown body" textarea readonly name="body" rows="16" { "\n" (field_text(&form.body,form.escaped_body).0) } }
                        }
                    }))
                }
                result => result,
            }
        })
        .await
}
