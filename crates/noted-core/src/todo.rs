//! Todos: stages, their statuses, the derived state and progress (§4.3, §5.2).

// Stub of WP-00: WP-11 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::fmt;

use serde::{Deserialize, Serialize};

/// The state of a todo. Only `Cancelled` is authoritative when stored; the others are derived
/// from the stages (§4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoState {
    /// At least one stage is neither done nor skipped.
    Open,
    /// Every stage is done or skipped.
    Done,
    /// Set explicitly by the user.
    Cancelled,
}

/// The status of one stage (D7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageStatus {
    /// `not_started`
    #[default]
    NotStarted,
    /// `in_progress`
    InProgress,
    /// `blocked`
    Blocked,
    /// `done`
    Done,
    /// `skipped`
    Skipped,
}

/// One stage of a todo.
#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    /// Short id (6 characters of `[a-z0-9]`), unique in the item.
    pub id: String,
    /// 1 to 200 characters, one line.
    pub name: String,
    /// The status.
    pub status: StageStatus,
    /// Optional one-line note.
    pub note: Option<String>,
    /// When the status last changed.
    pub updated: Option<jiff::Timestamp>,
    /// Unknown keys of this `[[todo.stages]]` table, kept as they are.
    pub extra: toml::Table,
}

/// The `[todo]` table of an item.
#[derive(Debug, Clone, PartialEq)]
pub struct Todo {
    /// Slug of the workflow the stages were copied from. Informational.
    pub workflow: Option<String>,
    /// The stored state; `normalize` rewrites it from the stages unless it is `Cancelled`.
    pub state: TodoState,
    /// Optional due date.
    pub due: Option<jiff::civil::Date>,
    /// The stages, at least one (D6).
    pub stages: Vec<Stage>,
    /// Unknown keys of the `[todo]` table, kept as they are.
    pub extra: toml::Table,
}

/// Stage counts of one todo or of a subtree (§4.3). `done` counts done and skipped stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Progress {
    /// Stages that are done or skipped.
    pub done: u32,
    /// All stages.
    pub total: u32,
    /// Stages in progress.
    pub in_progress: u32,
    /// Blocked stages.
    pub blocked: u32,
}

impl TodoState {
    /// The name used in files and in JSON: `open`, `done`, `cancelled`.
    pub fn as_str(&self) -> &'static str {
        match self {
            TodoState::Open => "open",
            TodoState::Done => "done",
            TodoState::Cancelled => "cancelled",
        }
    }
}

impl fmt::Display for TodoState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl StageStatus {
    /// All statuses, in the order the user interfaces offer them.
    pub const ALL: [StageStatus; 5] = [
        StageStatus::NotStarted,
        StageStatus::InProgress,
        StageStatus::Blocked,
        StageStatus::Done,
        StageStatus::Skipped,
    ];

    /// The name used in files and in JSON, for example `in_progress`.
    pub fn as_str(&self) -> &'static str {
        match self {
            StageStatus::NotStarted => "not_started",
            StageStatus::InProgress => "in_progress",
            StageStatus::Blocked => "blocked",
            StageStatus::Done => "done",
            StageStatus::Skipped => "skipped",
        }
    }

    /// Whether the stage counts as finished: done or skipped.
    pub fn is_finished(&self) -> bool {
        matches!(self, StageStatus::Done | StageStatus::Skipped)
    }
}

impl fmt::Display for StageStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Stage {
    /// A stage with a fresh id and the given name, not started.
    pub fn new(name: &str) -> Stage {
        todo!()
    }
}

impl Todo {
    /// A todo with the given stages and the state derived from them.
    pub fn new(workflow: Option<String>, stages: Vec<Stage>) -> Todo {
        todo!()
    }

    /// The stage counts of this todo.
    pub fn progress(&self) -> Progress {
        todo!()
    }

    /// The state that follows from the stored state and the stages: `Cancelled` if stored as
    /// such, else `Done` if every stage is finished, else `Open`.
    pub fn derived_state(&self) -> TodoState {
        todo!()
    }

    /// Open and at least one stage in progress.
    pub fn is_active(&self) -> bool {
        todo!()
    }

    /// Open, at least one stage blocked and none in progress.
    pub fn is_blocked(&self) -> bool {
        todo!()
    }

    /// The first stage that is neither done nor skipped: the one `tick` marks.
    pub fn next_stage(&self) -> Option<&Stage> {
        todo!()
    }

    /// The stage with the given id.
    pub fn stage(&self, id: &str) -> Option<&Stage> {
        todo!()
    }
}

impl Progress {
    /// Adds the counts of `other`; used for roll-ups.
    pub fn add(&mut self, other: Progress) {
        todo!()
    }

    /// Whether there is no stage at all (a note without todos below it).
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }
}
