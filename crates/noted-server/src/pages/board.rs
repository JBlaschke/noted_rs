//! The label board: its filters, column menus, native move controls and the toast.
use crate::{
    AppState,
    auth::{CsrfForm, SignedIn},
    pages::{
        layout::{self, PageError, PickKind, PickOption},
        todos,
    },
};
use axum::{
    Json,
    extract::{OriginalUri, Path, Query, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
};
use maud::{Html, html};
use noted_core::{
    Column, DocPath, Entry, Expect, Hash, Index, ItemId, Store, StoreError, TodoFilter, TodoState,
    TodoView,
    config::StoreConfig,
    limits::BOARD_COLUMN_CARDS,
    ops::{self, CardSlot, OpError},
};
use serde::Deserialize;
use std::collections::BTreeSet;

/// Board filters from the address bar.
#[derive(Default, Deserialize)]
pub struct BoardQuery {
    parent: Option<String>,
    tag: Option<String>,
    workflow: Option<String>,
    q: Option<String>,
    pub moved: Option<String>,
    pub hash: Option<String>,
    pub from: Option<String>,
    pub was: Option<String>,
}

/// Shows the status board.
pub async fn board(
    State(state): State<AppState>,
    user: SignedIn,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<BoardQuery>,
) -> Result<Response, PageError> {
    render_board(&state, &user, &uri, query, None).await
}

struct BoardError<'a> {
    status: StatusCode,
    message: String,
    columns: Option<&'a ColumnsForm>,
}

async fn render_board(
    state: &AppState,
    user: &SignedIn,
    uri: &Uri,
    query: BoardQuery,
    error: Option<BoardError<'_>>,
) -> Result<Response, PageError> {
    let index = state.index().await?;
    let (config, hash) = state.blocking(|store, _| ops::load_config(store)).await?;
    let next = clean_path(uri, &[]);
    let page = BoardPage {
        index: &index,
        config: &config,
        hash,
        user,
        next: &next,
        draft: error.as_ref().and_then(|e| e.columns),
    };
    let receipt = page.receipt(&query);
    let parent = query
        .parent
        .filter(|s| !s.is_empty())
        .map(|s| {
            let id: ItemId = s.parse().map_err(|_| PageError::NotFound)?;
            index.get(&id).ok_or(PageError::NotFound)
        })
        .transpose()?;
    let nonempty = |s: &String| !s.is_empty();
    let filter = TodoFilter {
        view: TodoView::All,
        tag: query.tag.filter(nonempty),
        workflow: query.workflow.filter(nonempty),
        text: query.q.filter(nonempty),
        ..Default::default()
    };
    let entries: BTreeSet<_> = index
        .todos(&filter)
        .into_iter()
        .filter_map(|id| index.get(&id))
        .filter(|e| parent.is_none_or(|p| e.id == p.id || index.ancestors(&e.id).contains(&p.id)))
        .map(|e| e.id)
        .collect();
    let mut board = index.board(&config.board.columns);
    let placeable = board
        .columns
        .iter()
        .filter(|c| c.label.is_none())
        .flat_map(|c| c.open.iter().chain(&c.closed))
        .filter(|id| {
            index
                .get(id)
                .and_then(|e| e.todo.as_ref())
                .is_some_and(|t| t.state != TodoState::Cancelled)
        })
        .count();
    for c in &mut board.columns {
        c.open.retain(|id| entries.contains(id));
        c.closed.retain(|id| entries.contains(id));
    }
    let status = error.as_ref().map_or(StatusCode::OK, |e| e.status);
    let toast = page.toast(receipt, error.as_ref());
    let content = html! {
        div data-live="board-controls" {
            form.board-filters method="get" action="/board" {
                (page.filter_fields(&filter))
                @if let Some(parent) = parent { input type="hidden" name="parent" value=(parent.id); }
                button { "Filter" }
                @if let Some(parent) = parent {
                    a.scope-chip href=(clean_path(uri, &["parent"])) title="Show the whole board again" { "In: " (&parent.title) " ✕" }
                }
            }
            @if config.board.columns.is_empty() {
                form method="post" action="/board/init" {
                    (layout::version_fields(user, hash))
                    p { "This board has no columns yet" }
                    p { "Adds the columns todo, doing, blocked and done and puts each todo in the column of its state." }
                    button { "Set up the board" }
                }
            }
        }
        p id="board-scroll-hint" { "To see more columns, scroll sideways or focus the board and use the left and right arrow keys." }
        div.board-columns data-live="board" data-board tabindex="0" role="region" aria-label="Board columns" aria-describedby="board-scroll-hint" {
            @for column in &board.columns {
                @if column.label.is_some() || !column.open.is_empty() || !column.closed.is_empty() { (page.column(column, placeable)) }
            }
            (page.add_column())
        }
        (toast)
    };
    Ok((
        status,
        layout::page(
            &layout::Layout {
                editor: false,
                title: "Board",
                tab: Some(layout::Tab::Board),
                user: Some(user),
                store: state.dashboard(),
            },
            content,
        ),
    )
        .into_response())
}

fn clean_path(uri: &Uri, extra_skip: &[&str]) -> String {
    let pairs =
        url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).filter(|(k, _)| {
            !matches!(k.as_ref(), "moved" | "hash" | "from" | "was")
                && !extra_skip.contains(&k.as_ref())
        });
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    if query.is_empty() {
        uri.path().into()
    } else {
        format!("{}?{query}", uri.path())
    }
}

struct BoardPage<'a> {
    index: &'a Index,
    config: &'a StoreConfig,
    hash: Hash,
    user: &'a SignedIn,
    next: &'a str,
    draft: Option<&'a ColumnsForm>,
}

impl BoardPage<'_> {
    fn versions(&self) -> Html {
        layout::version_fields(self.user, self.hash)
    }

    /// The labels that can become a column: every known label that is not one yet.
    fn free_labels(&self) -> Vec<String> {
        let columns = &self.config.board.columns;
        let mut names: BTreeSet<String> = self.index.labels().into_iter().map(|l| l.name).collect();
        names.extend(self.config.labels.keys().cloned());
        names.retain(|n| !columns.contains(n));
        names.into_iter().collect()
    }

    /// The picker of a column form: one label from those that are not columns, and the field
    /// `new` for a name that has no label yet.
    fn label_choice(&self, field: &str, draft: Option<&ColumnsForm>) -> Html {
        let picked = draft.map(|d| if field == "to" { &d.to } else { &d.column });
        let names = self.free_labels();
        let options: Vec<_> = names
            .iter()
            .map(|name| PickOption {
                value: name,
                label: layout::label_pill(name, self.config.labels.get(name), None),
                picked: picked.is_some_and(|p| p == name),
            })
            .collect();
        let new = draft.map(|d| d.new.as_str()).filter(|n| !n.is_empty());
        html! {
            (layout::picker(field, &options, false, PickKind::Own { was: &[], new_field: None }))
            label.pick-new { "New label" input type="text" name="new" autocomplete="off" value=[new]; }
        }
    }

    /// The Label and Workflow filters (pickers of one choice, posted as `tag` and `workflow`) and
    /// the text field `q`. A pop-over that holds no form is no `data-protect-open`, so the wrapper
    /// keeps a live refresh from closing it while the focus is in it.
    fn filter_fields(&self, filter: &TodoFilter) -> Html {
        let mut tags: BTreeSet<&String> = BTreeSet::new();
        let mut workflows: BTreeSet<&String> = BTreeSet::new();
        for todo_entry in self.index.entries() {
            if let Some(todo) = &todo_entry.todo {
                tags.extend(&todo_entry.tags);
                workflows.extend(&todo.workflow);
            }
        }
        tags.extend(&filter.tag);
        workflows.extend(&filter.workflow);
        let pick = |field: &str,
                    caption: &str,
                    values: BTreeSet<&String>,
                    current: &Option<String>| {
            let mut options = vec![PickOption {
                value: "",
                label: html! { "Any" },
                picked: current.is_none(),
            }];
            options.extend(values.into_iter().map(|value| PickOption {
                value,
                label: if field == "tag" {
                    layout::label_pill(value, self.config.labels.get(value), None)
                } else {
                    html! { (value) }
                },
                picked: current.as_ref() == Some(value),
            }));
            let summary = html! { (caption) ": " (current.as_deref().unwrap_or("Any")) };
            let panel = layout::picker(
                field,
                &options,
                false,
                PickKind::Own {
                    was: &[],
                    new_field: None,
                },
            );
            html! { div.board-filter data-protect-focus { (layout::pop(summary, panel, false)) } }
        };
        html! {
            (pick("tag", "Label", tags, &filter.tag))
            (pick("workflow", "Workflow", workflows, &filter.workflow))
            label { "Title" input name="q" value=[filter.text.as_deref()]; }
        }
    }

    fn cancel(&self) -> Html {
        html! { a.btn.secondary data-cancel href=(self.next) { "Cancel" } }
    }

    fn column(&self, c: &Column, placeable: usize) -> Html {
        let columns = &self.config.board.columns;
        let label = c.label.as_deref().unwrap_or_default();
        let menu = match &c.label {
            Some(label) => columns
                .iter()
                .position(|c| c == label)
                .map(|at| self.menu(label, at)),
            None if placeable > 0 && !columns.is_empty() => Some(self.unsorted_menu(placeable)),
            None => None,
        };
        let refused = c.label.is_some() && self.draft.is_some_and(|d| d.column == label);
        html! { details.board-column open[!c.open.is_empty() || refused] {
            summary.column-head {
                span.column-title { @if let Some(label) = &c.label {
                    (layout::label_pill(label, self.config.labels.get(label), None))
                } @else { "Unsorted" } }
                span.column-count aria-label={(c.open.len()) (if c.open.len() == 1 { " open card" } else { " open cards" })} { (c.open.len()) }
            }
            @if let Some(label) = &c.label {
                div.column-tools hidden {
                    button.column-handle.quiet type="button" hidden data-column-handle=(label) value=(label)
                        aria-label={"Move column " (label)} title="Drag to move; with the arrow keys, left or right" { "⠿" }
                    (layout::linked_label(label, self.config.labels.get(label)))
                }
            }
            @if let Some(menu) = menu { (menu) }
            div.column-body data-column=(label) { (self.half(c,&c.open,false)) }
            @if !c.closed.is_empty() { details data-closed=(label) {
                summary { "Closed (" (c.closed.len()) ")" }
                div.column-body { (self.half(c,&c.closed,true)) }
            } }
        } }
    }

    /// The menu of a column: each action is a form of its own with the `hash` of `noted.toml`.
    fn menu(&self, label: &str, at: usize) -> Html {
        let columns = &self.config.board.columns;
        let draft = self.draft.filter(|d| d.column == label);
        let of = |action: &str| draft.filter(|d| d.action == action);
        let carried = self
            .index
            .labels()
            .into_iter()
            .find(|l| l.name == label)
            .map_or(0, |l| l.items);
        let panel = html! {
            form method="post" action="/board/columns" data-unsaved[of("change").is_some()] {
                (self.versions()) input type="hidden" name="column" value=(label);
                p.menu-title { "Change the label of this column" }
                (self.label_choice("to", of("change")))
                (layout::button_row(vec![
                    html! { button name="action" value="change" { "Save" } },
                    self.cancel(),
                ]))
            }
            details.menu-item open[of("rename").is_some()] {
                summary { "Rename label…" }
                form method="post" action="/board/columns" data-unsaved[of("rename").is_some()] {
                    (self.versions()) input type="hidden" name="column" value=(label);
                    p { (carried) (if carried == 1 { " item carries it" } else { " items carry it" }) }
                    label { "New name" input type="text" name="to" required autocomplete="off" value=[of("rename").map(|d| d.to.as_str())]; }
                    (layout::button_row(vec![
                        html! { button name="action" value="rename" { "Rename" } },
                        self.cancel(),
                    ]))
                }
            }
            a href=(label_href(label)) { "Colour and description…" }
            div.menu-moves {
                @for (action, caption, off) in [("left", "Move left", at == 0), ("right", "Move right", at + 1 == columns.len())] {
                    form method="post" action="/board/columns" data-unsaved[of(action).is_some()] {
                        (self.versions()) input type="hidden" name="column" value=(label);
                        button.secondary name="action" value=(action) disabled[off] { (caption) }
                    }
                }
            }
            details.menu-item open[of("remove").is_some()] {
                summary { "Remove column" }
                form method="post" action="/board/columns" data-unsaved[of("remove").is_some()] {
                    (self.versions()) input type="hidden" name="column" value=(label);
                    p { "The label and its items stay" }
                    (layout::button_row(vec![
                        html! { button.danger name="action" value="remove" { "Remove" } },
                        self.cancel(),
                    ]))
                }
            }
        };
        let summary =
            html! { span aria-hidden="true" { "⋯" } span.sr-only { "Menu of column " (label) } };
        html! { div.column-menu data-column-menu=(label) { (layout::pop(summary, panel, draft.is_some())) } }
    }

    /// The menu of Unsorted: it only places the todos that no column holds.
    fn unsorted_menu(&self, placeable: usize) -> Html {
        let panel = html! {
            details.menu-item {
                summary { "Place unsorted todos by their state…" }
                form method="post" action="/board/init" {
                    (self.versions())
                    p { (placeable) (if placeable == 1 { " todo goes to the column of its state" } else { " todos go to the column of their state" }) }
                    (layout::button_row(vec![html! { button { "Place" } }, self.cancel()]))
                }
            }
        };
        let summary =
            html! { span aria-hidden="true" { "⋯" } span.sr-only { "Menu of column Unsorted" } };
        html! { div.column-menu data-column-menu="" { (layout::pop(summary, panel, false)) } }
    }

    /// The dashed control after the last column.
    fn add_column(&self) -> Html {
        let draft = self.draft.filter(|d| d.action == "add");
        let panel = html! {
            form method="post" action="/board/columns" data-unsaved[draft.is_some()] {
                (self.versions())
                p.menu-title { "Add a column for a label" }
                (self.label_choice("column", draft))
                (layout::button_row(vec![
                    html! { button name="action" value="add" { "Add" } },
                    self.cancel(),
                ]))
            }
        };
        html! { div.add-column data-add-column { (layout::pop(html! { "+ Add column" }, panel, draft.is_some())) } }
    }

    fn half(&self, column: &Column, cards: &[ItemId], closed: bool) -> Html {
        let label = column.label.as_deref();
        html! {
            @for (i,id) in cards.iter().take(BOARD_COLUMN_CARDS).enumerate() {
                @if let Some(entry) = self.index.get(id) {
                    article.card.todo-preview id={"card-" (id)} data-card=(id) data-hash=(entry.hash) aria-label=(&entry.title) {
                        (todos::summary(self.index,entry,self.config,label,true))
                        @let (previous, next) = if closed { (None, None) } else { (cards[..i].last(), cards.get(i+1)) };
                        (self.move_controls(entry, label, previous, next))
                    }
                }
            }
            @if cards.len() > BOARD_COLUMN_CARDS {
                @let more = format!("{} more",cards.len()-BOARD_COLUMN_CARDS);
                @if let Some(label) = label { a href={"/labels/" (label)} { (more) } } @else { span { (more) } }
            }
        }
    }

    fn move_controls(
        &self,
        entry: &Entry,
        label: Option<&str>,
        previous: Option<&ItemId>,
        next: Option<&ItemId>,
    ) -> Html {
        let action = format!("/items/{}/card", entry.id);
        let fields = self.card_fields(entry.hash);
        let columns = self.config.board.columns.iter().map(|s| Some(s.as_str()));
        html! { details data-protect-open {
            summary { "Move to" }
            form method="post" action=(&action) data-card-form {
                (fields) input type="hidden" name="slot" value="top";
                @for dest in std::iter::once(None).chain(columns).filter(|d| *d != label) {
                    button.secondary name="column" value=(dest.unwrap_or_default()) { (dest.unwrap_or("Unsorted")) }
                }
            }
            @for (anchor, slot, caption) in [(previous, "before", "Up"), (next, "after", "Down")] {
                @if let Some(anchor) = anchor {
                    form method="post" action=(&action) {
                        (fields) input type="hidden" name="column" value=(label.unwrap_or_default());
                        input type="hidden" name="anchor" value=(anchor);
                        button.secondary name="slot" value=(slot) { (caption) }
                    }
                }
            }
        } }
    }

    fn card_fields(&self, hash: Hash) -> Html {
        html! { (layout::version_fields(self.user,hash)) input type="hidden" name="config" value=(self.hash); input type="hidden" name="next" value=(self.next); }
    }

    /// What the address says about a move: the receipt with its Undo, or that the card changed.
    fn receipt(&self, query: &BoardQuery) -> Option<Receipt> {
        let id = query.moved.as_deref()?.parse::<ItemId>().ok()?;
        let entry = self.index.get(&id);
        let column = self.index.column_of(&id, &self.config.board.columns);
        let hash = query.hash.as_deref().and_then(|s| s.parse::<Hash>().ok());
        if let (Some(entry), Some(column), Some(hash)) = (entry, column, hash)
            && entry.hash == hash
        {
            let text = format!(
                "Moved {} to {}",
                cut(&entry.title),
                column.as_deref().unwrap_or("Unsorted")
            );
            let from = query.from.as_deref().unwrap_or_default();
            let back = from.is_empty() || self.config.board.columns.iter().any(|c| c == from);
            let undo = back.then(|| html! {
                form method="post" action={"/items/" (id) "/card"} {
                    (self.card_fields(hash)) input type="hidden" name="column" value=(from);
                    input type="hidden" name="slot" value="rank"; input type="hidden" name="rank" value=(query.was.as_deref().unwrap_or_default()); button { "Undo" }
                }
            });
            return Some(Receipt::Moved { text, undo });
        }
        let title = entry.map_or_else(|| id.to_string(), |e| e.title.clone());
        Some(Receipt::Changed(format!(
            "{} has changed since the move",
            cut(&title)
        )))
    }

    /// The one fixed box of the page. A refusal has no Undo; an Undo that was refused because
    /// the card changed says so, as the receipt does.
    fn toast(&self, receipt: Option<Receipt>, error: Option<&BoardError<'_>>) -> Html {
        let (text, undo) = match (receipt, error) {
            (Some(Receipt::Changed(text)), Some(e)) if e.status == StatusCode::CONFLICT => {
                (text, None)
            }
            (_, Some(e)) => (e.message.clone(), None),
            (Some(Receipt::Moved { text, undo }), None) => (text, undo),
            (Some(Receipt::Changed(text)), None) => (text, None),
            (None, None) => (String::new(), None),
        };
        // A `slot` is `display: contents`: the v1.2 rule for `[data-move-message]` in the
        // compact part of board.css then draws no bar around the fixed toast.
        html! { slot data-move-message { (layout::toast(html! { (text) }, undo)) } }
    }
}

/// A refusal as one plain sentence: no file name and no form key.
fn words(error: &OpError) -> String {
    match error {
        OpError::Store(StoreError::Stale { path, .. }) if *path == DocPath::config() => {
            "the board's columns changed since this page was drawn; reload".to_owned()
        }
        OpError::Store(StoreError::Stale { .. }) => {
            "a card changed since this page was drawn; reload".to_owned()
        }
        OpError::NotAColumn(name) if name.is_empty() => "choose a column".to_owned(),
        OpError::Invalid(problems) => problems
            .iter()
            .map(|p| p.message.as_str())
            .collect::<Vec<_>>()
            .join("; "),
        other => other.to_string(),
    }
}

/// What the address of a move says about the card.
enum Receipt {
    Moved { text: String, undo: Option<Html> },
    Changed(String),
}

/// A title as the toast shows it: at most 40 characters.
fn cut(title: &str) -> String {
    const SHOWN: usize = 40;
    if title.chars().count() <= SHOWN {
        return title.to_owned();
    }
    let mut cut: String = title.chars().take(SHOWN).collect();
    cut.push('…');
    cut
}

fn label_href(label: &str) -> String {
    let segment: String = url::form_urlencoded::byte_serialize(label.as_bytes()).collect();
    format!("/labels/{}", segment.replace('+', "%20"))
}

/// JSON reply to a successful card move.
#[derive(serde::Serialize)]
pub struct CardAnswer {
    pub hash: String,
    pub column: Option<String>,
    pub from: Option<String>,
    pub was: Option<String>,
}

/// Submitted fields for move card.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct CardForm {
    pub hash: String,
    pub config: String,
    pub column: String,
    pub slot: String,
    pub anchor: String,
    pub rank: String,
    pub next: String,
}

fn invalid(key: &str, message: &str) -> OpError {
    OpError::Invalid(vec![noted_core::Problem {
        key: key.into(),
        message: message.into(),
    }])
}

fn label_name(name: &str) -> Result<(), OpError> {
    if noted_core::item::is_tag(name) {
        return Ok(());
    }
    Err(invalid(
        "label",
        &format!(
            "use lowercase letters, digits, - and _, from 1 to {} characters",
            noted_core::limits::MAX_TAG_CHARS
        ),
    ))
}

fn shown_hash(value: &str) -> Result<Hash, OpError> {
    value
        .parse()
        .map_err(|_| invalid("hash", "invalid version"))
}

fn stale(path: DocPath, current: Hash) -> OpError {
    StoreError::Stale {
        path,
        current: Some(current),
    }
    .into()
}

impl CardForm {
    fn slot(&self) -> Result<CardSlot, OpError> {
        let anchor = || {
            self.anchor
                .parse()
                .map_err(|_| invalid("anchor", "invalid card id"))
        };
        match self.slot.as_str() {
            "top" => Ok(CardSlot::Top),
            "end" => Ok(CardSlot::End),
            "before" => Ok(CardSlot::Before(anchor()?)),
            "after" => Ok(CardSlot::After(anchor()?)),
            "rank" if self.rank.is_empty() => Ok(CardSlot::Rank(None)),
            "rank" => Ok(CardSlot::Rank(Some(
                self.rank
                    .parse()
                    .map_err(|_| invalid("rank", "invalid rank"))?,
            ))),
            _ => Err(invalid("slot", "unknown placement")),
        }
    }

    fn apply(
        &self,
        store: &Store,
        index: &Index,
        seq: u64,
        id: ItemId,
        actor: &str,
    ) -> Result<CardAnswer, OpError> {
        let hash = shown_hash(&self.hash)?;
        let config_hash = shown_hash(&self.config)?;
        let (config, current) = ops::load_config(store)?;
        if current != config_hash {
            return Err(stale(DocPath::config(), current));
        }
        let entry = index.get(&id).ok_or(OpError::NotFound(id))?;
        if entry.hash != hash {
            return Err(stale(DocPath::item(&id), entry.hash));
        }
        let todo = entry.todo.as_ref().ok_or(OpError::NotATodo(id))?;
        let from = index.column_of(&id, &config.board.columns).flatten();
        let was = todo.rank.as_ref().map(ToString::to_string);
        let column = (!self.column.is_empty()).then_some(self.column.as_str());
        let change = ops::move_card(
            store,
            index,
            seq,
            &id,
            column,
            self.slot()?,
            Expect::Hash(hash),
            &config_hash,
            actor,
        )?;
        let hash = change
            .hash
            .ok_or_else(|| StoreError::Io(std::io::Error::other("missing move receipt")))?;
        Ok(CardAnswer {
            hash: hash.to_string(),
            column: column.map(str::to_owned),
            from,
            was,
        })
    }
}

async fn refusal(
    state: &AppState,
    user: &SignedIn,
    uri: &Uri,
    query: BoardQuery,
    error: OpError,
    columns: Option<&ColumnsForm>,
) -> Result<Response, PageError> {
    let status = match &error {
        e if e.is_stale() => StatusCode::CONFLICT,
        OpError::NotFound(_) => return Err(PageError::NotFound),
        OpError::Invalid(_)
        | OpError::NotATodo(_)
        | OpError::NotAColumn(_)
        | OpError::LabelExists(_)
        | OpError::UnknownLabel(_)
        | OpError::NoRank { .. } => StatusCode::UNPROCESSABLE_ENTITY,
        _ => return Err(error.into()),
    };
    render_board(
        state,
        user,
        uri,
        query,
        Some(BoardError {
            status,
            message: words(&error),
            columns,
        }),
    )
    .await
}

fn snapshot_failure(error: StoreError) -> Result<Response, PageError> {
    match error {
        StoreError::Io(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            "board kept changing; retry the move",
        )
            .into_response()),
        other => Err(other.into()),
    }
}

/// Move card page.
pub async fn move_card(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
    headers: HeaderMap,
    CsrfForm(form): CsrfForm<CardForm>,
) -> Result<Response, PageError> {
    let id = id.parse::<ItemId>().map_err(|_| PageError::NotFound)?;
    let next = if form.next.is_empty() {
        "/board"
    } else {
        &form.next
    };
    if !next.starts_with('/')
        || next.starts_with("//")
        || next.contains('\\')
        || !next.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(PageError::BadRequest("invalid return path".into()));
    }
    // HTTP request URIs omit fragments. Preserve the submitted suffix separately
    // while editing only the query portion of this local return address.
    let (path_query, fragment) = next.split_at(next.find('#').unwrap_or(next.len()));
    let fragment = if fragment.is_empty() {
        format!("#card-{id}")
    } else {
        fragment.to_owned()
    };
    let uri: Uri = path_query
        .parse()
        .map_err(|_| PageError::BadRequest("invalid return path".into()))?;
    let mut query: BoardQuery =
        serde_html_form::from_str(uri.query().unwrap_or_default()).unwrap_or_default();
    if form.slot == "rank" {
        query.moved = Some(id.to_string());
        query.hash = Some(form.hash.clone());
        query.from = Some(form.column.clone());
        query.was = Some(form.rank.clone());
    }
    let (index, seq) = match state.index_at_head().await {
        Ok(snapshot) => snapshot,
        Err(error) => return snapshot_failure(error),
    };
    let actor = user.actor.clone();
    let answer = match state
        .blocking(move |store, _| form.apply(store, &index, seq, id, &actor))
        .await
    {
        Ok(answer) => answer,
        Err(e) => return refusal(&state, &user, &uri, query, e, None).await,
    };
    if headers
        .get("accept")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| h.split(',').any(|m| m.trim() == "application/json"))
    {
        return Ok(Json(answer).into_response());
    }
    let mut next = clean_path(&uri, &[]);
    next.push(if next.contains('?') { '&' } else { '?' });
    let receipt = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("moved", &id.to_string())
        .append_pair("hash", &answer.hash)
        .append_pair("from", answer.from.as_deref().unwrap_or_default())
        .append_pair("was", answer.was.as_deref().unwrap_or_default())
        .finish();
    next.push_str(&receipt);
    next.push_str(&fragment);
    Ok(Redirect::to(&next).into_response())
}

/// Submitted fields for initialize board.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct InitForm {
    pub hash: String,
}

/// Initialize board page.
pub async fn init(
    State(state): State<AppState>,
    user: SignedIn,
    CsrfForm(form): CsrfForm<InitForm>,
) -> Result<Response, PageError> {
    let actor = user.actor.clone();
    match state
        .blocking(move |store, _| ops::board_init(store, &shown_hash(&form.hash)?, &actor))
        .await
    {
        Ok(_) => Ok(Redirect::to("/board").into_response()),
        Err(e) => {
            refusal(
                &state,
                &user,
                &Uri::from_static("/board"),
                BoardQuery::default(),
                e,
                None,
            )
            .await
        }
    }
}

/// Submitted fields for board columns.
///
/// Every action carries `hash`, the version of `noted.toml` the page showed, and `column`, the
/// column it acts on (for `add`, the label chosen in the picker). `change` and `add` take the
/// label from exactly one of `to` (`column` for `add`) and `new`; `rename` takes the new name in
/// `to`; `move` takes the column that the moved one goes before in `anchor`, empty for the end.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ColumnsForm {
    pub hash: String,
    pub action: String,
    pub column: String,
    pub to: String,
    pub new: String,
    pub anchor: String,
}

fn position(columns: &[String], name: &str) -> Result<usize, OpError> {
    columns
        .iter()
        .position(|c| c == name)
        .ok_or_else(|| OpError::NotAColumn(name.to_owned()))
}

impl ColumnsForm {
    /// The label that a picker and a typed name together name: exactly one of them, a valid
    /// name that is not a column yet.
    fn chosen(&self, picked: &str, columns: &[String]) -> Result<String, OpError> {
        let name = match (picked.is_empty(), self.new.is_empty()) {
            (false, true) => picked,
            (true, false) => &self.new,
            (true, true) => return Err(invalid("label", "choose a label or type a new one")),
            (false, false) => {
                return Err(invalid(
                    "label",
                    "choose a label or type a new one, not both",
                ));
            }
        };
        label_name(name)?;
        if columns.iter().any(|c| c == name) {
            return Err(invalid("label", &format!("{name} is already a column")));
        }
        Ok(name.to_owned())
    }

    fn apply(&self, store: &Store, actor: &str) -> Result<(), OpError> {
        let hash = shown_hash(&self.hash)?;
        let (config, current) = ops::load_config(store)?;
        if hash != current {
            return Err(stale(DocPath::config(), current));
        }
        let mut columns = config.board.columns;
        match self.action.as_str() {
            "add" => {
                let name = self.chosen(&self.column, &columns)?;
                columns.push(name);
            }
            "change" => {
                let at = position(&columns, &self.column)?;
                columns[at] = self.chosen(&self.to, &columns)?;
            }
            "left" => {
                let at = position(&columns, &self.column)?;
                if at == 0 {
                    return Err(invalid("action", "the column is already the first"));
                }
                columns.swap(at, at - 1);
            }
            "right" => {
                let at = position(&columns, &self.column)?;
                if at + 1 == columns.len() {
                    return Err(invalid("action", "the column is already the last"));
                }
                columns.swap(at, at + 1);
            }
            "move" => {
                if self.anchor == self.column {
                    return Err(invalid("anchor", "a column cannot go before itself"));
                }
                let moved = columns.remove(position(&columns, &self.column)?);
                let at = if self.anchor.is_empty() {
                    columns.len()
                } else {
                    position(&columns, &self.anchor)?
                };
                columns.insert(at, moved);
            }
            "remove" => {
                let at = position(&columns, &self.column)?;
                columns.remove(at);
            }
            "rename" => {
                position(&columns, &self.column)?;
                label_name(&self.to)?;
                ops::rename_label(store, &self.column, &self.to, &hash, actor)?;
                return Ok(());
            }
            _ => return Err(invalid("action", "invalid column action")),
        }
        if columns.len() > noted_core::limits::MAX_BOARD_COLUMNS {
            return Err(invalid(
                "label",
                &format!(
                    "a board has at most {} columns",
                    noted_core::limits::MAX_BOARD_COLUMNS
                ),
            ));
        }
        ops::set_columns(store, &columns, Expect::Hash(hash), actor)?;
        Ok(())
    }
}

/// Board columns page.
pub async fn columns(
    State(state): State<AppState>,
    user: SignedIn,
    CsrfForm(form): CsrfForm<ColumnsForm>,
) -> Result<Response, PageError> {
    let actor = user.actor.clone();
    let draft = form.clone();
    let result = state
        .blocking(move |store, _| form.apply(store, &actor))
        .await;
    match result {
        Ok(()) => Ok(Redirect::to("/board").into_response()),
        Err(e) => {
            refusal(
                &state,
                &user,
                &Uri::from_static("/board"),
                BoardQuery::default(),
                e,
                Some(&draft),
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn changing_head_asks_for_a_retry_without_claiming_a_stale_card() {
        let response =
            snapshot_failure(StoreError::Io(std::io::ErrorKind::WouldBlock.into())).unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], b"board kept changing; retry the move");
    }
}
