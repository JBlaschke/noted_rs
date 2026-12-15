//! The todo query of the index: views, filters and sort orders.

use serde::{Deserialize, Serialize};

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
