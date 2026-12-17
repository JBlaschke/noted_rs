//! The label board, its native move controls and move receipts.
use crate::{
    AppState,
    auth::{CsrfForm, SignedIn},
    pages::{
        layout::{self, PageError},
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
    };
    let receipt = page.move_message(&query);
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
    let setup = board
        .columns
        .iter()
        .filter(|c| c.label.is_none())
        .flat_map(|c| c.open.iter().chain(&c.closed))
        .any(|id| {
            index
                .get(id)
                .and_then(|e| e.todo.as_ref())
                .is_some_and(|t| t.state != TodoState::Cancelled)
        });
    for c in &mut board.columns {
        c.open.retain(|id| entries.contains(id));
        c.closed.retain(|id| entries.contains(id));
    }
    let status = error.as_ref().map_or(StatusCode::OK, |e| e.status);
    let content = html! {
        div data-move-message role="status" {
            @if let Some(err) = &error { p role="alert" { (&err.message) } }
            (receipt)
        }
        div data-live="board-controls" {
            form method="get" action="/board" {
                (todos::filter_fields(&index, &filter))
                @if let Some(parent) = parent { input type="hidden" name="parent" value=(parent.id); }
                button { "Filter" }
            }
            @if let Some(parent) = parent {
                p { "Subtree: " (layout::item_ref(&index, parent)) " · " a href=(clean_path(uri, &["parent"])) { "Clear subtree" } }
            }
            (page.column_controls(error.as_ref().and_then(|e| e.columns)))
            @if config.board.columns.is_empty() || setup {
                form method="post" action="/board/init" {
                    (layout::version_fields(user, hash))
                    @if config.board.columns.is_empty() {
                        p { "This board has no columns yet" }
                        p { "Adds the columns todo, doing, blocked and done and puts each todo in the column of its state." }
                        button { "Set up the board" }
                    } @else { button { "Place unsorted todos by their state" } }
                }
            }
        }
        p id="board-scroll-hint" { "To see more columns, scroll sideways or focus the board and use the left and right arrow keys." }
        div.board-columns data-live="board" data-board tabindex="0" role="region" aria-label="Board columns" aria-describedby="board-scroll-hint" { @for column in &board.columns {
            @if column.label.is_some() || !column.open.is_empty() || !column.closed.is_empty() { (page.column(column)) }
        } }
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
}

impl BoardPage<'_> {
    fn column_controls(&self, draft: Option<&ColumnsForm>) -> Html {
        let columns = &self.config.board.columns;
        let versions = layout::version_fields(self.user, self.hash);
        let names: BTreeSet<_> = self
            .index
            .labels()
            .into_iter()
            .map(|l| l.name)
            .chain(self.config.labels.keys().cloned())
            .collect();
        html! { details.board-settings data-protect-open open[draft.is_some()] {
            summary { "Columns" }
            @for (i,c) in columns.iter().enumerate() {
                form method="post" action="/board/columns" { (versions) input type="hidden" name="column" value=(c);
                    (layout::linked_label(c,self.config.labels.get(c)))
                    button.secondary name="action" value="left" disabled[i==0] aria-label={"Move " (c) " left"} { "←" }
                    button.secondary name="action" value="right" disabled[i+1==columns.len()] aria-label={"Move " (c) " right"} { "→" }
                    button.secondary name="action" value="remove" { "Remove" }
                }
            }
            form method="post" action="/board/columns" data-unsaved[draft.is_some_and(|d|d.action=="add")] {
                (versions) label { "Label" input name="column" list="column-labels" required value=[draft.filter(|d|d.action=="add").map(|d|&d.column)]; }
                datalist id="column-labels" { @for label in names { option value=(label); } }
                button name="action" value="add" { "Add column" }
            }
        } }
    }

    fn column(&self, c: &Column) -> Html {
        let label = c.label.as_deref().unwrap_or_default();
        html! { details.board-column open[!c.open.is_empty()] {
            summary {
                @if let Some(label) = &c.label { (layout::linked_label(label, self.config.labels.get(label))) }
                @else { "Unsorted" }
                " " span.column-count aria-label={(c.open.len()) " open cards"} { (c.open.len()) }
            }
            div.column-body data-column=(label) { (self.half(c,&c.open,false)) }
            @if !c.closed.is_empty() { details data-closed=(label) {
                summary { "Closed (" (c.closed.len()) ")" }
                div.column-body { (self.half(c,&c.closed,true)) }
            } }
        } }
    }

    fn half(&self, column: &Column, cards: &[ItemId], closed: bool) -> Html {
        let label = column.label.as_deref();
        html! {
            @for (i,id) in cards.iter().take(BOARD_COLUMN_CARDS).enumerate() {
                @if let Some(entry) = self.index.get(id) {
                    article.card.todo-preview data-card=(id) data-hash=(entry.hash) aria-label=(&entry.title) {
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

    fn move_message(&self, query: &BoardQuery) -> Html {
        let Some(id) = query
            .moved
            .as_deref()
            .and_then(|s| s.parse::<ItemId>().ok())
        else {
            return html! {};
        };
        let entry = self.index.get(&id);
        let column = self.index.column_of(&id, &self.config.board.columns);
        let hash = query.hash.as_deref().and_then(|s| s.parse::<Hash>().ok());
        html! {
            @if let (Some(entry), Some(column), Some(hash)) = (entry, column, hash) && entry.hash == hash {
                "Moved " (&entry.title) " to " (column.as_deref().unwrap_or("Unsorted"))
                form method="post" action={"/items/" (id) "/card"} {
                    (self.card_fields(hash)) input type="hidden" name="column" value=(query.from.as_deref().unwrap_or_default());
                    input type="hidden" name="slot" value="rank"; input type="hidden" name="rank" value=(query.was.as_deref().unwrap_or_default()); button { "Undo" }
                }
            } @else {
                @if let Some(entry) = entry { (&entry.title) } @else { (id) }
                " has changed since the move"
            }
        }
    }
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
            message: error.to_string(),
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
    let fragment = fragment.to_owned();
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
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ColumnsForm {
    pub hash: String,
    pub action: String,
    pub column: String,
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
        .blocking(move |store, _| {
            let hash = shown_hash(&form.hash)?;
            let (config, current) = ops::load_config(store)?;
            if hash != current {
                return Err(stale(DocPath::config(), current));
            }
            let mut columns = config.board.columns;
            if form.action == "add" {
                columns.push(form.column);
            } else {
                let i = columns
                    .iter()
                    .position(|c| c == &form.column)
                    .ok_or(OpError::NotAColumn(form.column))?;
                match form.action.as_str() {
                    "left" if i > 0 => columns.swap(i, i - 1),
                    "right" if i + 1 < columns.len() => columns.swap(i, i + 1),
                    "remove" => {
                        columns.remove(i);
                    }
                    _ => return Err(invalid("action", "invalid column action")),
                }
            }
            ops::set_columns(store, &columns, Expect::Hash(hash), &actor)
        })
        .await;
    match result {
        Ok(_) => Ok(Redirect::to("/board").into_response()),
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
