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
    Json, extract::{OriginalUri, Path, Query, State}, http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
};
use maud::{Html, html};
use noted_core::{Column, DocPath, Expect, Hash, Index, ItemId, Store, StoreError, TodoFilter, TodoState, TodoView, config::StoreConfig, limits::BOARD_COLUMN_CARDS, ops::{self, CardSlot, OpError}};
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

// Column names, definitions and the form version must all come from the same bytes.
fn marker(store: &Store) -> Result<(StoreConfig, Hash), StoreError> {
    let path = DocPath::config();
    let (bytes, hash) = store.read(&path)?.ok_or_else(|| StoreError::NotAStore(store.dir().into()))?;
    let config = StoreConfig::parse(&bytes).map_err(|e| StoreError::Invalid { path, reason:e.to_string() })?;
    Ok((config,hash))
}

struct BoardError<'a> {
    status: StatusCode,
    message: String,
    columns: Option<&'a ColumnsForm>,
}

async fn render_board(state: &AppState, user: &SignedIn, uri: &Uri, query: BoardQuery, error: Option<BoardError<'_>>) -> Result<Response, PageError> {
    let index = state.index().await?;
    let (config, hash) = state.blocking(|store,_| marker(store)).await?;
    let next = clean_path(uri, &[]);
    let page = BoardPage { index: &index, config: &config, hash, user, next: &next };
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
        .map(|e| e.id).collect();
    let mut board = index.board(&config.board.columns);
    let setup = board.columns.iter().filter(|c|c.label.is_none()).flat_map(|c| c.open.iter().chain(&c.closed)).any(|id| index.get(id).and_then(|e|e.todo.as_ref()).is_some_and(|t|t.state != TodoState::Cancelled));
    for c in &mut board.columns { c.open.retain(|id|entries.contains(id)); c.closed.retain(|id|entries.contains(id)); }
    let status = error.as_ref().map_or(StatusCode::OK, |e|e.status);
    let content = html! {
        div data-move-message role="status" { @if let Some(err) = &error { p { (&err.message) } } (receipt) }
        div data-live="board-controls" {
        form method="get" action="/board" { (todos::filter_fields(&index,&filter))
            @if let Some(parent)=parent { input type="hidden" name="parent" value=(parent.id); }
            button { "Filter" }
        }
        @if let Some(parent)=parent {
            @let params = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).filter(|(k,_)| k!="parent");
            @let rest = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(params).finish();
            p { "Subtree: " (layout::item_ref(&index,parent)) " · " a href={"/board?" (rest)} { "Clear subtree" } }
        }
        (page.column_controls(error.as_ref().and_then(|e|e.columns)))
        @if config.board.columns.is_empty() || setup {
            form method="post" action="/board/init" {
                (layout::version_fields(user,hash))
                @if config.board.columns.is_empty() {
                    p { "This board has no columns yet" }
                    p { "Adds the columns todo, doing, blocked and done and puts each todo in the column of its state." }
                    button { "Set up the board" }
                } @else { button { "Place unsorted todos by their state" } }
            }
        }
        }
        div.board-columns data-live="board" data-board { @for column in &board.columns {
            @if column.label.is_some() || !column.open.is_empty() || !column.closed.is_empty() { (page.column(column)) }
        } }
    };
    Ok((status,layout::page(
        &layout::Layout {
            editor: false,
            title: "Board",
            tab: Some(layout::Tab::Board),
            user: Some(user),
            store: state.dashboard(),
        },
        content,
    ))
    .into_response())
}

fn clean_path(uri: &Uri, extra_skip: &[&str]) -> String {
    let pairs = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).filter(|(k,_)| !matches!(k.as_ref(),"moved"|"hash"|"from"|"was") && !extra_skip.contains(&k.as_ref()));
    let query = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish();
    if query.is_empty() { uri.path().into() } else { format!("{}?{query}",uri.path()) }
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
        let versions = layout::version_fields(self.user,self.hash);
        let names: BTreeSet<_> = self.index.labels().into_iter().map(|l|l.name).chain(self.config.labels.keys().cloned()).collect();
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

    fn column(&self,c: &Column) -> Html {
        let label = c.label.as_deref().unwrap_or_default();
        html! { details.board-column open[!c.open.is_empty()] {
            summary { @if let Some(label) = &c.label { (layout::linked_label(label,self.config.labels.get(label))) } @else { "Unsorted" } span.column-count { (c.open.len()) } }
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
                    article.card.todo-preview data-card=(id) data-hash=(entry.hash) {
                        (todos::summary(self.index,entry,self.config,label,true))
                        details data-protect-open { summary { "Move to" }
                            form method="post" action={"/items/" (id) "/card"} data-card-form {
                                (self.card_fields(entry.hash)) input type="hidden" name="slot" value="top";
                                @for dest in std::iter::once(None).chain(self.config.board.columns.iter().map(|s|Some(s.as_str()))) {
                                    @if dest != label { button.secondary name="column" value=(dest.unwrap_or_default()) { (dest.unwrap_or("Unsorted")) } }
                                }
                            }
                            @if !closed {
                                @for (anchor,slot,caption) in [(i.checked_sub(1).and_then(|p|cards.get(p)),"before","Up"),(cards.get(i+1),"after","Down")] {
                                    @if let Some(anchor) = anchor { form method="post" action={"/items/" (id) "/card"} {
                                        (self.card_fields(entry.hash)) input type="hidden" name="column" value=(label.unwrap_or_default());
                                        input type="hidden" name="anchor" value=(anchor); button.secondary name="slot" value=(slot) { (caption) }
                                    } }
                                }
                            }
                        }
                    }
                }
            }
            @if cards.len() > BOARD_COLUMN_CARDS {
                @let more = format!("{} more",cards.len()-BOARD_COLUMN_CARDS);
                @if let Some(label) = label { a href={"/labels/" (label)} { (more) } } @else { span { (more) } }
            }
        }
    }

    fn card_fields(&self, hash: Hash) -> Html {
        html! { (layout::version_fields(self.user,hash)) input type="hidden" name="config" value=(self.hash); input type="hidden" name="next" value=(self.next); }
    }

    fn move_message(&self, query: &BoardQuery) -> Html {
        let Some(id) = query.moved.as_deref().and_then(|s|s.parse::<ItemId>().ok()) else { return html!{}; };
        let entry = self.index.get(&id);
        let column = self.index.column_of(&id,&self.config.board.columns);
        let hash = query.hash.as_deref().and_then(|s|s.parse::<Hash>().ok());
        html! { "Moved " (entry.map_or_else(||id.to_string(),|e|e.title.clone())) " to " (column.as_ref().and_then(|c|c.as_deref()).unwrap_or("Unsorted"))
            @if let Some(hash) = hash && column.is_some() && entry.is_some_and(|e|e.hash==hash) {
                form method="post" action={"/items/" (id) "/card"} {
                    (self.card_fields(hash)) input type="hidden" name="column" value=(query.from.as_deref().unwrap_or_default());
                    input type="hidden" name="slot" value="rank"; input type="hidden" name="rank" value=(query.was.as_deref().unwrap_or_default()); button { "Undo" }
                }
            } @else { "; it has changed since" }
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

/// Move card page.
pub async fn move_card(
    State(state): State<AppState>,
    _user: SignedIn,
    _path: axum::extract::Path<String>,
    _headers: axum::http::HeaderMap,
    _form: CsrfForm<CardForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Move card",
        layout::Tab::Board,
        state.dashboard(),
    ))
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
    _user: SignedIn,
    _form: CsrfForm<InitForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Initialize board",
        layout::Tab::Board,
        state.dashboard(),
    ))
}

/// Submitted fields for board columns.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ColumnsForm {
    pub hash: String,
    pub action: String,
    pub column: String,
}

/// Board columns page.
pub async fn columns(
    State(state): State<AppState>,
    _user: SignedIn,
    _form: CsrfForm<ColumnsForm>,
) -> Result<Response, PageError> {
    Ok(layout::not_implemented(
        "Board columns",
        layout::Tab::Board,
        state.dashboard(),
    ))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn board_placeholders_use_native_session_and_csrf() {
        crate::app::dashboard_forms::assert_placeholders(&[
            ("POST", "/items/id/card", "Move card"),
            ("POST", "/board/init", "Initialize board"),
            ("POST", "/board/columns", "Board columns"),
        ])
        .await;
    }
}
