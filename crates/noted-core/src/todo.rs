//! Todos: stages, their statuses, the derived state and progress (§4.3, §5.2).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Returns the civil date of an instant in the given time zone.
pub fn date_in_zone(now: jiff::Timestamp, zone: &jiff::tz::TimeZone) -> jiff::civil::Date {
    zone.to_datetime(now).date()
}

/// Returns the civil date on this machine, using UTC if its time zone is unknown.
pub fn local_date(now: jiff::Timestamp) -> jiff::civil::Date {
    date_in_zone(now, &jiff::tz::TimeZone::system())
}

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
    /// Stage ids this stage depends on.
    pub needs: Vec<String>,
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
    /// Optional board rank.
    pub rank: Option<crate::PosKey>,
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
        Stage {
            // v1.1 adapter: WP-102b replaces this body.
            needs: vec![],
            id: crate::id::short_id(),
            name: name.into(),
            status: StageStatus::NotStarted,
            note: None,
            updated: None,
            extra: toml::Table::new(),
        }
    }
}

impl Todo {
    /// Whether this stage waits for a prerequisite.
    pub fn is_waiting(&self, _stage: &str) -> bool {
        todo!()
    }

    /// A todo with the given stages and the state derived from them.
    pub fn new(workflow: Option<String>, stages: Vec<Stage>) -> Todo {
        let mut todo = Todo {
            // v1.1 adapter: WP-102b replaces this body.
            rank: None,
            workflow,
            stages,
            state: TodoState::Open,
            due: None,
            extra: toml::Table::new(),
        };
        todo.state = todo.derived_state();
        todo
    }

    /// The stage counts of this todo.
    pub fn progress(&self) -> Progress {
        let mut counts = Progress::default();
        for stage in &self.stages {
            counts.total += 1;
            match stage.status {
                StageStatus::Done | StageStatus::Skipped => counts.done += 1,
                StageStatus::InProgress => counts.in_progress += 1,
                StageStatus::Blocked => counts.blocked += 1,
                StageStatus::NotStarted => (),
            }
        }
        counts
    }

    /// The state that follows from the stored state and the stages: `Cancelled` if stored as
    /// such, else `Done` if every stage is finished, else `Open`.
    pub fn derived_state(&self) -> TodoState {
        if self.state == TodoState::Cancelled {
            TodoState::Cancelled
        } else if self.next_stage().is_none() {
            TodoState::Done
        } else {
            TodoState::Open
        }
    }

    /// Open and at least one stage in progress.
    pub fn is_active(&self) -> bool {
        self.state != TodoState::Cancelled
            && self
                .stages
                .iter()
                .any(|s| s.status == StageStatus::InProgress)
    }

    /// Open, at least one stage blocked and none in progress.
    pub fn is_blocked(&self) -> bool {
        let progress = self.progress();
        self.state != TodoState::Cancelled && progress.blocked != 0 && progress.in_progress == 0
    }

    /// The first stage that is neither done nor skipped: the one `tick` marks.
    pub fn next_stage(&self) -> Option<&Stage> {
        self.stages.iter().find(|s| !s.status.is_finished())
    }

    /// The stage with the given id.
    pub fn stage(&self, id: &str) -> Option<&Stage> {
        self.stages.iter().find(|s| s.id == id)
    }
}

impl Progress {
    /// Adds the counts of `other`; used for roll-ups.
    pub fn add(&mut self, other: Progress) {
        self.done = self.done.saturating_add(other.done);
        self.total = self.total.saturating_add(other.total);
        self.in_progress = self.in_progress.saturating_add(other.in_progress);
        self.blocked = self.blocked.saturating_add(other.blocked);
    }

    /// Whether there is no stage at all (a note without todos below it).
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StageStatus::*;

    fn checklist(statuses: &[StageStatus]) -> Todo {
        Todo::new(
            None,
            statuses
                .iter()
                .map(|status| Stage {
                    // v1.1 adapter: WP-102b replaces this body.
                    needs: vec![],
                    status: *status,
                    ..Stage::new("step")
                })
                .collect(),
        )
    }

    #[test]
    fn civil_dates_cross_local_midnight() {
        for (hour, before, after) in [
            (9, "2026-12-14T14:59:59Z", "2026-12-14T15:00:00Z"),
            (-8, "2026-12-15T07:59:59Z", "2026-12-15T08:00:00Z"),
        ] {
            let zone = jiff::tz::TimeZone::fixed(jiff::tz::offset(hour));
            assert_eq!(
                date_in_zone(before.parse().unwrap(), &zone),
                jiff::civil::date(2026, 12, 14)
            );
            assert_eq!(
                date_in_zone(after.parse().unwrap(), &zone),
                jiff::civil::date(2026, 12, 15)
            );
        }
    }

    #[test]
    fn progress_counts_done_and_skipped() {
        let todo = checklist(&StageStatus::ALL);
        assert_eq!(
            todo.progress(),
            Progress {
                done: 2,
                total: 5,
                in_progress: 1,
                blocked: 1
            }
        );
    }

    #[test]
    fn derived_state_uses_completion() {
        assert_eq!(checklist(&[]).derived_state(), TodoState::Done);
        assert_eq!(checklist(&[Done, Skipped]).state, TodoState::Done);
        let mut todo = checklist(&[Skipped, Blocked, NotStarted]);
        todo.state = TodoState::Done;
        assert_eq!(todo.derived_state(), TodoState::Open);
        assert_eq!(todo.next_stage(), todo.stage(&todo.stages[1].id));
    }

    #[test]
    fn in_progress_takes_precedence_over_blocked() {
        let mut todo = checklist(&[Blocked, InProgress]);
        assert!(todo.is_active() && !todo.is_blocked());
        todo.stages.pop();
        assert!(todo.is_blocked() && !todo.is_active());
        todo.state = TodoState::Cancelled;
        assert!(!todo.is_blocked() && !todo.is_active());
    }

    #[test]
    fn roll_up_adds_own_counts_of_non_cancelled_todos() {
        let mut sum = Progress::default();
        assert!(sum.is_empty());
        let mut cancelled = checklist(&[Done]);
        cancelled.state = TodoState::Cancelled;
        for todo in [
            cancelled,
            checklist(&[Skipped, Blocked]),
            checklist(&[InProgress]),
        ] {
            if todo.derived_state() != TodoState::Cancelled {
                sum.add(todo.progress());
            }
        }
        assert_eq!(
            sum,
            Progress {
                done: 1,
                total: 3,
                in_progress: 1,
                blocked: 1
            }
        );
    }

    #[test]
    fn reopening_rechecks_the_stages() {
        for (status, expected) in [(Done, TodoState::Done), (NotStarted, TodoState::Open)] {
            let mut todo = checklist(&[status]);
            todo.state = TodoState::Cancelled;
            assert_eq!(todo.derived_state(), TodoState::Cancelled);
            todo.state = TodoState::Open;
            assert_eq!(todo.derived_state(), expected);
        }
    }
}
