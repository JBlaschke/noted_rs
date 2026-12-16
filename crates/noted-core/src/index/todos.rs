//! The todo query of the index: views, filters and sort orders.

use crate::{Entry, Index, ItemId, TodoState};
use serde::{Deserialize, Serialize};

/// The board state of a todo, including explicitly cancelled todos.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkState {
    /// Every stage is still waiting.
    NotStarted,
    /// Work has begun or a stage is complete.
    InProgress,
    /// A stage is blocked and none is active.
    Blocked,
    /// All stages are complete.
    Done,
    /// Explicitly cancelled; omitted from board columns.
    Cancelled,
}

/// Classifies an entry by the board rule; a note has no state.
pub fn work_state(entry: &Entry) -> Option<WorkState> {
    let todo = entry.todo.as_ref()?;
    Some(match todo.state {
        TodoState::Cancelled => WorkState::Cancelled,
        TodoState::Done => WorkState::Done,
        TodoState::Open if todo.blocked => WorkState::Blocked,
        TodoState::Open if todo.active || entry.progress.done > 0 => WorkState::InProgress,
        TodoState::Open => WorkState::NotStarted,
    })
}

pub(super) fn query(index: &Index, filter: &TodoFilter) -> Vec<ItemId> {
    let text = filter.text.as_ref().map(|s| s.to_lowercase());
    let mut matches = Vec::new();
    for id in &index.tree.order {
        let entry = &index.entries[id];
        let Some(todo) = &entry.todo else { continue };
        let visible = match filter.view {
            TodoView::All => true,
            TodoView::Open => todo.state == TodoState::Open,
            TodoView::Done => todo.state == TodoState::Done,
            TodoView::Cancelled => todo.state == TodoState::Cancelled,
            TodoView::Active => todo.active,
            TodoView::Blocked => todo.blocked,
        };
        if visible
            && filter
                .tag
                .as_ref()
                .is_none_or(|tag| entry.tags.contains(tag))
            && filter
                .workflow
                .as_ref()
                .is_none_or(|w| todo.workflow.as_ref() == Some(w))
            && text
                .as_ref()
                .is_none_or(|q| entry.title.to_lowercase().contains(q))
        {
            matches.push((entry, todo));
        }
    }
    match filter.sort {
        TodoSort::Due => matches.sort_by_key(|(_, t)| (t.due.is_none(), t.due)),
        TodoSort::Updated => matches.sort_by_key(|(e, _)| std::cmp::Reverse(e.updated)),
        TodoSort::Tree => (),
    }
    matches.into_iter().map(|(e, _)| e.id).collect()
}

/// Which todos a list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoView {
    /// Open with a stage in progress.
    Active,
    /// Open with a blocked stage and none in progress.
    Blocked,
    /// Every open todo, active and blocked ones included.
    #[default]
    Open,
    /// Done.
    Done,
    /// Cancelled.
    Cancelled,
    /// Every todo.
    All,
}

/// The order of a todo list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoSort {
    /// By due date, todos without one last; ties in tree order.
    #[default]
    Due,
    /// By `updated`, newest first.
    Updated,
    /// In the order of the tree, depth first; lost items last.
    Tree,
}

/// The filter of [`crate::Index::todos`]. The default shows every open todo by due date.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TodoFilter {
    /// The view.
    #[serde(default)]
    pub view: TodoView,
    /// Only todos with this tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Only todos made from this workflow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    /// Only todos whose title contains this text (any case).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The order.
    #[serde(default)]
    pub sort: TodoSort,
}

impl TodoView {
    /// The name used in query strings and on the command line, for example `active`.
    pub fn as_str(&self) -> &'static str {
        match self {
            TodoView::Active => "active",
            TodoView::Blocked => "blocked",
            TodoView::Open => "open",
            TodoView::Done => "done",
            TodoView::Cancelled => "cancelled",
            TodoView::All => "all",
        }
    }
}

impl TodoSort {
    /// The name used in query strings: `due`, `updated`, `tree`.
    pub fn as_str(&self) -> &'static str {
        match self {
            TodoSort::Due => "due",
            TodoSort::Updated => "updated",
            TodoSort::Tree => "tree",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Hash, Item, Kind, StageStatus::*};

    #[test]
    fn work_state_from_stages() {
        let bytes = include_bytes!(
            "../../../../tests/fixtures/store-basic/items/01M9SY6DNVZS8JAG15ZS5YMNRZ.md"
        );
        let mut item = Item::parse(bytes).unwrap();
        let mut index = Index::default();
        for (first, second, state, expected) in [
            (
                NotStarted,
                NotStarted,
                TodoState::Open,
                WorkState::NotStarted,
            ),
            (Done, NotStarted, TodoState::Open, WorkState::InProgress),
            (Skipped, NotStarted, TodoState::Open, WorkState::InProgress),
            (Blocked, Done, TodoState::Open, WorkState::Blocked),
            (Blocked, InProgress, TodoState::Open, WorkState::InProgress),
            (Done, Skipped, TodoState::Open, WorkState::Done),
            (Done, Skipped, TodoState::Cancelled, WorkState::Cancelled),
        ] {
            let todo = item.todo.as_mut().unwrap();
            todo.stages.truncate(2);
            todo.stages[0].status = first;
            todo.stages[1].status = second;
            todo.state = state;
            index.insert(item.clone(), Hash::of(bytes));
            assert_eq!(work_state(index.get(&item.id).unwrap()), Some(expected));
        }
        item.kind = Kind::Note;
        item.todo = None;
        let id = item.id;
        index.insert(item, Hash::of(bytes));
        assert_eq!(work_state(index.get(&id).unwrap()), None);
    }
}
