//! Tree navigation for the full store or a subtree.
use crate::app::AppState;
use crate::auth::SignedIn;
use crate::pages::layout::{self, Layout, PageError, Tab};
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use maud::{Html, html};
use noted_core::{Index, ItemId, LabelDef};
use std::collections::BTreeMap;

// An explicit stack also works for a deeply nested user-created tree. Only fixed
// structural tags bypass Maud; every item-derived fragment goes through html!.
fn branches(index: &Index, roots: &[ItemId], defs: &BTreeMap<String, LabelDef>) -> Html {
    let today = layout::today();
    let mut out = String::from("<ul>");
    let mut stack: Vec<_> = roots.iter().rev().map(Some).collect();
    while let Some(node) = stack.pop() {
        let Some(id) = node else {
            out.push_str("</ul></details></li>");
            continue;
        };
        let Some(entry) = index.get(id) else { continue };
        let label = html! { span.tree-row {
            (layout::kind_glyph(entry.kind))
            a.tree-title href={"/items/" (entry.id)} { span { (&entry.title) } }
            span.tree-meta {
                @if let Some(state) = layout::work_state(entry) { (layout::state_badge(state)) }
                (layout::progress(index.rollup(id)))
                (layout::due_date(entry.todo.as_ref().and_then(|t| t.due), today))
                (layout::labels(&entry.tags, defs))
            }
        } };

        let children = index.children(id);
        if children.is_empty() {
            out.push_str(&html! {li {(label)}}.into_string());
        } else {
            out.push_str("<li><details data-tree-node id=\"tree-");
            out.push_str(&id.to_string());
            out.push_str("\" open><summary>");
            out.push_str(&label.into_string());
            out.push_str("</summary><ul>");
            stack.push(None);
            stack.extend(children.iter().rev().map(Some));
        }
    }
    out.push_str("</ul>");
    Html::from_already_escaped(out)
}

fn browser(index: &Index, root: Option<ItemId>, defs: &BTreeMap<String, LabelDef>) -> Html {
    html! { nav.tree-browser.card aria-label="Item tree" {
        (branches(index, root.as_ref().map(std::slice::from_ref).unwrap_or(index.roots()), defs))
        @if root.is_none() && !index.lost().is_empty() { h2 {"Lost and found"} (branches(index,index.lost(),defs)) }
        @if root.is_none() && !index.unreadable().is_empty() { h2 {"Unreadable items"} ul { @for bad in index.unreadable() { li title=(bad.path) { (bad.error) } } } }
    } }
}

async fn page(
    state: AppState,
    user: SignedIn,
    root: Option<ItemId>,
) -> Result<Response, PageError> {
    let tree = state
        .blocking(move |store, index| {
            if root.is_some_and(|id| index.get(&id).is_none()) {
                return Err(PageError::NotFound);
            }
            Ok(browser(index, root, &store.config()?.labels))
        })
        .await?;
    Ok(layout::page(
        &Layout {
            editor: false,
            title: "Tree",
            tab: Some(Tab::Items),
            user: Some(&user),
            store: state.dashboard(),
        },
        html! {
            nav.tree-actions aria-label="New top-level item" {
                a.btn.secondary href="/items/new?kind=note" { "New note" }
                a.btn.secondary href="/items/new?kind=todo" { "New todo" }
            }
            (tree)
        },
    )
    .into_response())
}
/// Browse all items, including lost items.
pub async fn tree(State(state): State<AppState>, user: SignedIn) -> Result<Response, PageError> {
    page(state, user, None).await
}
/// Browse a single subtree.
pub async fn subtree(
    State(state): State<AppState>,
    user: SignedIn,
    Path(id): Path<String>,
) -> Result<Response, PageError> {
    page(
        state,
        user,
        Some(id.parse().map_err(|_| PageError::NotFound)?),
    )
    .await
}
