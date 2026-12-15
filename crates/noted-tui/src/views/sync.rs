//! Local sync status, parked versions and automatic sync scheduling.

use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent};
use jiff::Timestamp;
use noted_core::limits::AUTO_SYNC_IDLE;
use noted_sync::{ParkedContent, SyncStatus};
use ratatui::{Frame, layout::Rect, widgets::Paragraph};

use crate::app::{ConflictAction, Effect, Message, Msg, State, SyncIndicator, ViewId};
use crate::keymap::{self, Action};
use crate::widgets::prompt::{Answer, Prompt};
use crate::worker::Job;

/// Local status and the tick times that drive automatic synchronization.
#[derive(Debug, Clone, Default)]
pub struct SyncState {
    status: Option<SyncStatus>,
    selected: usize,
    scroll: u16,
    column: u16,
    detail: Option<Box<ParkedContent>>,
    confirming: Option<String>,
    conflict_job: Option<(String, ConflictAction)>,
    initialized: bool,
    last_run: Option<Timestamp>,
    changed: Option<Timestamp>,
    changed_during_sync: Option<Timestamp>,
    seq: Option<u64>,
    // A snapshot after a pull may include writes made by the engine itself.
    after_pull: Option<Vec<noted_core::DocPath>>,
    verify_change: Option<(Timestamp, Vec<noted_core::DocPath>)>,
    busy: bool,
    offline: bool,
    reading: bool,
    read_again: bool,
}

impl SyncState {
    pub(crate) const READY: bool = true;

    fn refresh(&mut self) -> Vec<Effect> {
        if self.reading {
            self.read_again = true;
            vec![]
        } else {
            self.reading = true;
            vec![Effect::Job(Job::Status)]
        }
    }

    fn selected_id(&self) -> Option<&str> {
        Some(&self.status.as_ref()?.parked.get(self.selected)?.id)
    }

    fn conflict(&mut self, id: String, action: ConflictAction) -> Vec<Effect> {
        if self.conflict_job.is_some() {
            return vec![];
        }
        self.conflict_job = Some((id.clone(), action));
        vec![Effect::Job(Job::Conflict { id, action })]
    }
}

fn elapsed(now: Timestamp, then: Timestamp, delay: Duration) -> bool {
    now.duration_since(then).unsigned_abs() >= delay && now >= then
}

/// Queues at most one sync until the worker replies.
fn queue(state: &mut State) -> Vec<Effect> {
    if state.sync.busy {
        return vec![];
    }
    state.sync.busy = true;
    state.sync.last_run = Some(state.shared.now);
    state.sync.changed = None;
    vec![Effect::Job(Job::Sync)]
}

/// Handles worker replies and scheduling even while the view is hidden.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    let sync = &mut state.sync;
    let remote = state.shared.sync != SyncIndicator::NoRemote;
    let now = state.shared.now;
    Some(match msg {
        Msg::Tick(_) if remote => {
            let mut jobs = vec![];
            if !sync.initialized {
                sync.initialized = true;
                // The entry-point's initial snapshot may arrive after the first tick.
                if !state.shared.store_name.is_empty() {
                    sync.seq = Some(state.shared.seq);
                }
                jobs.extend(sync.refresh());
            }
            if state.shared.auto_sync_interval.is_some_and(|interval| {
                sync.last_run
                    .is_none_or(|last| elapsed(now, last, interval))
                    || sync
                        .changed
                        .is_some_and(|last| elapsed(now, last, AUTO_SYNC_IDLE))
            }) {
                jobs.extend(queue(state));
            }
            jobs
        }
        Msg::Go(ViewId::Sync) if remote => sync.refresh(),
        Msg::Reloaded(s) if remote => {
            let previous = sync.seq.replace(s.seq);
            let after_pull = sync.after_pull.take();
            if previous == Some(s.seq) {
                return None;
            }
            if let Some(pending) = after_pull {
                sync.verify_change = Some((now, pending));
            } else if previous.is_some() {
                if sync.busy {
                    sync.changed_during_sync = Some(now);
                } else {
                    sync.changed = Some(now);
                }
            }
            sync.refresh()
        }
        Msg::OpDone(done) if remote && done.result.is_ok() => {
            sync.changed = Some(now);
            vec![]
        }
        Msg::Edited { result: Ok(()), .. } | Msg::ArchiveDone { result: Ok(_), .. } if remote => {
            sync.changed = Some(now);
            vec![]
        }
        Msg::SyncStarted => {
            sync.verify_change = None;
            sync.after_pull = None;
            if !sync.busy {
                sync.changed = None;
                sync.last_run = Some(now);
            }
            sync.busy = true;
            vec![]
        }
        Msg::SyncDone(result) => {
            sync.busy = false;
            sync.offline = result.as_ref().as_ref().is_err_and(|e| e.offline);
            let during = sync.changed_during_sync.take();
            if let Ok(report) = result.as_ref() {
                if let Some(at) = during {
                    sync.verify_change = Some((at, report.pending.clone()));
                }
                if report.pulled > 0 || report.merged > 0 {
                    sync.after_pull = Some(report.pending.clone());
                }
                let mut summary = format!(
                    "pulled {}, merged {}, pushed {}",
                    report.pulled, report.merged, report.pushed
                );
                if let Some(path) = report.recovery.first() {
                    summary.push_str(&format!("; recovery copy: {}", path.display()));
                }
                state.shared.message = Some(Message::info(summary));
                // Only Status counts all open conflicts. Do not present this run's count as the total.
                state.shared.sync = SyncIndicator::Unknown;
            } else {
                sync.changed = sync.changed.max(during);
            }
            sync.refresh()
        }
        Msg::SyncStatus(result) => {
            sync.reading = false;
            if let Ok(status) = result.as_ref() {
                let selected = sync
                    .selected_id()
                    .and_then(|id| status.parked.iter().position(|c| c.id == id));
                sync.selected = selected
                    .unwrap_or_else(|| sync.selected.min(status.parked.len().saturating_sub(1)));
                sync.status = Some(status.clone());
                if sync
                    .detail
                    .as_ref()
                    .is_some_and(|c| Some(c.meta.id.as_str()) != sync.selected_id())
                {
                    sync.detail = None;
                }
                if !sync.read_again
                    && let Some((at, expected)) = sync.verify_change.take()
                    && status.pending != expected
                    && !status.pending.is_empty()
                {
                    sync.changed = sync.changed.max(Some(at));
                }
            }
            if sync.busy {
                state.shared.sync = SyncIndicator::Syncing;
            } else if sync.offline {
                state.shared.sync = SyncIndicator::Offline;
            }
            if std::mem::take(&mut sync.read_again) {
                sync.refresh()
            } else {
                vec![]
            }
        }
        Msg::Key(key) => return handle_key(state, *key),
        Msg::PromptDone {
            tag: "drop",
            answer,
            ..
        } => {
            let id = sync.confirming.take()?;
            if *answer == Answer::Yes {
                sync.conflict(id, ConflictAction::Drop)
            } else {
                vec![]
            }
        }
        Msg::ConflictDone { id, action, result } => {
            if sync.conflict_job.as_ref() != Some(&(id.clone(), *action)) {
                return None;
            }
            sync.conflict_job = None;
            match result {
                Ok(Some(c)) if Some(id.as_str()) == sync.selected_id() => {
                    sync.scroll = 0;
                    sync.column = 0;
                    sync.detail = Some(c.clone())
                }
                Ok(None) => {
                    sync.detail = None;
                    if *action == ConflictAction::Restore {
                        sync.changed = Some(now);
                    }
                    return Some(sync.refresh());
                }
                Err(e) => state.shared.message = Some(Message::error(&e.message)),
                _ => (),
            }
            vec![]
        }
        _ => return None,
    })
}

fn handle_key(state: &mut State, key: KeyEvent) -> Option<Vec<Effect>> {
    let sync = &mut state.sync;
    match key.code {
        KeyCode::Esc if sync.detail.take().is_some() => {
            sync.scroll = 0;
            return Some(vec![]);
        }
        KeyCode::Right if sync.detail.is_some() => {
            sync.column = sync.column.saturating_add(state.shared.size.0 / 2);
            return Some(vec![]);
        }
        KeyCode::Left if sync.detail.is_some() => {
            sync.column = sync.column.saturating_sub(state.shared.size.0 / 2);
            return Some(vec![]);
        }
        KeyCode::PageUp => {
            sync.scroll = sync
                .scroll
                .saturating_sub(state.shared.size.1.saturating_sub(2));
            return Some(vec![]);
        }
        KeyCode::PageDown => {
            sync.scroll = sync
                .scroll
                .saturating_add(state.shared.size.1.saturating_sub(2));
            return Some(vec![]);
        }
        _ => (),
    }
    let action = keymap::action(ViewId::Sync, key)?;
    let id = sync.selected_id()?.to_owned();
    let last = sync.status.as_ref()?.parked.len() - 1;
    match action {
        Action::Up => sync.selected = sync.selected.saturating_sub(1),
        Action::Down => sync.selected = (sync.selected + 1).min(last),
        Action::First => sync.selected = 0,
        Action::Last => sync.selected = last,
        Action::Open => return Some(sync.conflict(id, ConflictAction::Show)),
        Action::Restore => return Some(sync.conflict(id, ConflictAction::Restore)),
        Action::Delete => {
            state.prompt = Some(Prompt::confirm(
                ViewId::Sync,
                "drop",
                &format!("drop parked conflict {id}?"),
            ));
            sync.confirming = Some(id);
        }
        _ => return None,
    }
    sync.detail = None;
    let row = 5 + sync.status.as_ref()?.pending.len() + sync.selected;
    sync.scroll = u16::try_from(row)
        .unwrap_or(u16::MAX)
        .saturating_sub(state.shared.size.1.saturating_sub(2));
    Some(vec![])
}

/// Draws the local status and the two versions of an opened conflict.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    let sync = &state.sync;
    let mut lines = vec!["Sync".to_string()];
    if let Some(c) = &sync.detail {
        lines.push(format!("{}  {}", c.meta.path, c.meta.id));
        lines.push(format!("Parked at: {}", c.meta.at));
        lines.push(format!(
            "Base: {}",
            c.meta
                .base
                .map_or_else(|| "absent".into(), |h| h.to_string())
        ));
        lines.push(format!("Local: {}", c.meta.local));
        lines.push(format!("Remote: {}", c.meta.remote));
        for field in &c.meta.conflicts {
            lines.push(format!(
                "{}: {} → {}",
                field.key,
                field.local.as_deref().unwrap_or("(removed)"),
                field.remote.as_deref().unwrap_or("(removed)")
            ));
        }
        lines.push(format!(
            "Local (parked):\n{}",
            String::from_utf8_lossy(&c.local)
        ));
        lines.push(format!(
            "Remote (winner):\n{}",
            String::from_utf8_lossy(&c.remote)
        ));
    } else if let Some(status) = &sync.status {
        lines.push(format!(
            "Remote: {}",
            status.remote.as_deref().unwrap_or("none")
        ));
        lines.push(format!(
            "Last sync: {}",
            status
                .last_sync
                .map_or_else(|| "never".into(), |t| t.to_string())
        ));
        lines.push(format!("Pending documents ({})", status.pending.len()));
        lines.extend(status.pending.iter().map(ToString::to_string));
        lines.push(format!(
            "Parked conflicts ({})  Enter show  R restore  d drop",
            status.parked.len()
        ));
        for (i, c) in status.parked.iter().enumerate() {
            lines.push(format!(
                "{} {}  {}",
                if i == sync.selected { ">" } else { " " },
                c.path,
                c.id
            ));
        }
    } else {
        lines.push(
            if state.shared.sync == SyncIndicator::NoRemote {
                "No remote configured"
            } else {
                "Reading local status…"
            }
            .into(),
        );
    }
    let text = lines.join("\n");
    let last = text
        .lines()
        .count()
        .saturating_sub(usize::from(area.height));
    let scroll = sync.scroll.min(u16::try_from(last).unwrap_or(u16::MAX));
    frame.render_widget(
        Paragraph::new(text).scroll((
            scroll,
            if sync.detail.is_some() {
                sync.column
            } else {
                0
            },
        )),
        area,
    );
}
