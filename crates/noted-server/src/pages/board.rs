//! The todo status board.
use crate::{
    AppState,
    auth::SignedIn,
    pages::{
        layout::{self, BoardState, PageError},
        todos,
    },
};
use axum::{
    extract::{OriginalUri, Query, State},
    response::{IntoResponse, Response},
};
use maud::html;
use noted_core::{ItemId, TodoFilter, TodoView};
use serde::Deserialize;

/// Board filters from the address bar.
#[derive(Deserialize)]
pub struct BoardQuery {
    parent: Option<ItemId>,
    tag: Option<String>,
    workflow: Option<String>,
    q: Option<String>,
}

/// Shows the status board.
pub async fn board(
    State(state): State<AppState>,
    user: SignedIn,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<BoardQuery>,
) -> Result<Response, PageError> {
    let index = state.index().await?;
    let parent = query
        .parent
        .map(|id| index.get(&id).ok_or(PageError::NotFound))
        .transpose()?;
    let nonempty = |s: &String| !s.is_empty();
    let filter = TodoFilter {
        view: TodoView::All,
        tag: query.tag.filter(nonempty),
        workflow: query.workflow.filter(nonempty),
        text: query.q.filter(nonempty),
        ..Default::default()
    };
    let entries = index
        .todos(&filter)
        .into_iter()
        .filter_map(|id| index.get(&id))
        .filter(|e| parent.is_none_or(|p| e.id == p.id || index.ancestors(&e.id).contains(&p.id)))
        .collect::<Vec<_>>();
    let next = uri.to_string();
    let content = html! { div data-live="board" {
        form method="get" action="/board" { (todos::filter_fields(&index,&filter))
            @if let Some(parent)=parent { input type="hidden" name="parent" value=(parent.id); }
            button { "Filter" }
        }
        @if let Some(parent)=parent {
            @let params = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).filter(|(k,_)| k!="parent");
            @let rest = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(params).finish();
            p { "Subtree: " (layout::item_ref(&index,parent)) " · " a href={"/board?" (rest)} { "Clear subtree" } }
        }
        div.board-columns { @for column in [BoardState::NotStarted,BoardState::InProgress,BoardState::Blocked,BoardState::Done] {
            @let mut cards = entries.iter().copied().filter(|e|layout::board_state(e)==Some(column)).collect::<Vec<_>>();
            @let count = cards.len();
            @if column==BoardState::Done { @let _ = cards.sort_by_key(|e|std::cmp::Reverse(e.updated)); @let _ = cards.truncate(20); }
            details.board-column open[column!=BoardState::Done] {
                summary { (layout::state_badge(column)) span.column-count { (count) } }
                div.column-body {
                    @for entry in cards { (todos::overview(&index,entry,&user,&next,true)) }
                    @if count==0 { p.empty-column { "No todos" } }
                    @if column==BoardState::Done && count>20 { a href="/todos?view=done" { "View all " (count) " done todos" } }
                }
            }
        } }
    } };
    Ok(layout::page(
        &layout::Layout {
            title: "Board",
            tab: Some(layout::Tab::Board),
            user: Some(&user),
            store: state.dashboard(),
        },
        content,
    )
    .into_response())
}
