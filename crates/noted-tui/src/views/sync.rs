//! Local sync status, parked versions and automatic sync scheduling.

use crate::widgets::panel::Panel;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use jiff::Timestamp;
use noted_core::limits::AUTO_SYNC_IDLE;
use noted_sync::{ParkedContent, SyncStatus};
use ratatui::{Frame, layout::Rect, text::Line, widgets::Paragraph};

use crate::app::{ConflictAction, Effect, Message, Msg, SizeClass, State, SyncIndicator, ViewId};
use crate::keymap::{self, Action};
use crate::widgets::prompt::{Answer, Prompt};
use crate::worker::Job;

/// The outer width of the list of the wide layout (§9 "Sync and Help").
const LIST_WIDTH: u16 = 40;

/// Local status and the tick times that drive automatic synchronization.
#[derive(Debug, Clone, Default)]
pub struct SyncState {
    status: Option<SyncStatus>,
    recovery: Vec<String>,
    // Row relative to the start of the parked list; recovery rows follow it.
    selected: usize,
    scroll: usize,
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

    pub(crate) fn can_act_on_selection(&self) -> bool {
        self.selected_id().is_some() && self.conflict_job.is_none()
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
                let counts = format!(
                    "pulled {}, merged {}, pushed {}",
                    report.pulled, report.merged, report.pushed
                );
                let summary = if report.recovery.is_empty() {
                    counts
                } else {
                    sync.recovery = report
                        .recovery
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect();
                    if sync.selected_id().is_none() {
                        sync.selected = sync.status.as_ref().map_or(0, |s| s.parked.len());
                        sync.scroll = 0;
                    }
                    format!("S: recovery; {counts}")
                };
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
                let recovery_row = sync
                    .status
                    .as_ref()
                    .and_then(|s| sync.selected.checked_sub(s.parked.len()));
                sync.selected = match recovery_row {
                    Some(row) if !sync.recovery.is_empty() => status.parked.len() + row,
                    _ => selected.unwrap_or_else(|| {
                        sync.selected.min(status.parked.len().saturating_sub(1))
                    }),
                };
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
    if !(key.modifiers - KeyModifiers::SHIFT).is_empty() {
        return None;
    }
    let (list, side) = areas(state);
    let width = list.width;
    let body_height = usize::from(list.height.max(1));
    let pan = side.map_or(state.shared.size.0, |side| side.width) / 2;
    if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
        if let Some((next, first)) = page_target(state, key.code == KeyCode::PageDown) {
            let sync = &mut state.sync;
            sync.scroll = next;
            if let Some(first) = first {
                // Keep the selection on screen when paging into read-only recovery paths.
                sync.selected = (first + sync.selected)
                    .clamp(next, next + body_height - 1)
                    .saturating_sub(first);
            }
        }
        return Some(vec![]);
    }
    let sync = &mut state.sync;
    match key.code {
        KeyCode::Esc if sync.detail.take().is_some() => {
            // The wide list kept the selection in view by itself while the detail was open.
            sync.scroll = if side.is_some() {
                let (lines, first) = overview(sync, state.shared.sync, width, side.is_none());
                selection_scroll(sync, first, lines.len(), body_height)
            } else {
                0
            };
            return Some(vec![]);
        }
        KeyCode::Right if sync.detail.is_some() => {
            sync.column = sync.column.saturating_add(pan);
            return Some(vec![]);
        }
        KeyCode::Left if sync.detail.is_some() => {
            sync.column = sync.column.saturating_sub(pan);
            return Some(vec![]);
        }
        _ => (),
    }
    let action = keymap::action(ViewId::Sync, key)?;
    match action {
        Action::Up | Action::Down | Action::First | Action::Last => {
            let (lines, first) = overview(sync, state.shared.sync, width, side.is_none());
            let last = lines.len().saturating_sub(first + 1);
            let selected = sync.selected.min(last);
            sync.selected = match action {
                Action::Up => selected.saturating_sub(1),
                Action::Down => (selected + 1).min(last),
                Action::First => 0,
                _ => last,
            };
            sync.scroll = (first + sync.selected).saturating_sub(body_height - 1);
        }
        Action::Open | Action::Restore => {
            let id = sync.selected_id()?.to_owned();
            let action = if action == Action::Open {
                ConflictAction::Show
            } else {
                ConflictAction::Restore
            };
            return Some(sync.conflict(id, action));
        }
        Action::Delete if sync.can_act_on_selection() => {
            let id = sync.selected_id()?.to_owned();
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
    Some(vec![])
}

/// Whether the two-column layout is drawn; the compact one is v1.2's.
fn is_wide(state: &State) -> bool {
    state.shared.class() != SizeClass::Compact
}

/// The inner areas of the list and, in the wide layout, of the detail beside it.
fn areas(state: &State) -> (Rect, Option<Rect>) {
    let body = crate::app::body_area(state);
    if !is_wide(state) || empty_overview(&state.sync, state.shared.sync) {
        return (Panel::inner(body), None);
    }
    let (list, side) = split(body);
    (Panel::inner(list), Some(Panel::inner(side)))
}

fn split(area: Rect) -> (Rect, Rect) {
    let width = LIST_WIDTH.min(area.width);
    let list = Rect { width, ..area };
    let side = Rect {
        x: area.x + width,
        width: area.width - width,
        ..area
    };
    (list, side)
}

/// The first row of the list for which the selection is in view.
fn selection_scroll(sync: &SyncState, first: usize, lines: usize, height: usize) -> usize {
    let height = height.max(1);
    (first + sync.selected + 1)
        .saturating_sub(height)
        .min(lines.saturating_sub(height))
}

/// Draws the local status and the two versions of an opened conflict.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    let theme = &state.shared.theme;
    let sync = &state.sync;
    let focused = state.prompt.is_none();
    if !is_wide(state) || empty_overview(sync, state.shared.sync) {
        let inner = Panel::new("Sync", None, focused).draw(theme, frame, area);
        if let Some(c) = &sync.detail {
            draw_text(
                state,
                frame,
                inner,
                detail_text(c, theme.ascii),
                sync.scroll,
            );
        } else {
            draw_overview(state, frame, inner, false);
        }
        return;
    }
    let (list, side) = split(area);
    let list = Panel::new("Sync", None, focused && sync.detail.is_none()).draw(theme, frame, list);
    let name = match sync.selected_id() {
        Some(id) => format!("Conflict {id}"),
        None => "Conflict".into(),
    };
    let side = Panel::new(&name, None, focused && sync.detail.is_some()).draw(theme, frame, side);
    draw_overview(state, frame, list, true);
    match &sync.detail {
        Some(c) => draw_text(state, frame, side, detail_text(c, theme.ascii), sync.scroll),
        None => draw_side(state, frame, side),
    }
}

fn draw_text(state: &State, frame: &mut Frame, area: Rect, text: String, scroll: usize) {
    let last = text
        .lines()
        .count()
        .saturating_sub(usize::from(area.height));
    let rows: Vec<_> = text
        .lines()
        .skip(scroll.min(last))
        .take(usize::from(area.height))
        .map(Line::raw)
        .collect();
    frame.render_widget(Paragraph::new(rows).scroll((0, state.sync.column)), area);
}

/// What the wide layout shows beside the list while no version is open.
fn draw_side(state: &State, frame: &mut Frame, area: Rect) {
    let theme = &state.shared.theme;
    let sync = &state.sync;
    let parked = sync.status.as_ref().map_or(0, |s| s.parked.len());
    let mut rows: Vec<Line> = vec![];
    if let Some(c) = sync
        .status
        .as_ref()
        .and_then(|s| s.parked.get(sync.selected))
    {
        rows.extend(detail_header(c, theme.ascii).into_iter().map(Line::raw));
        rows.push(Line::default());
        rows.push(theme.detail("Enter shows both versions, R restores the parked one, d drops it"));
    } else if sync.selected >= parked && !sync.recovery.is_empty() {
        rows.push(theme.detail("Recovery path: a copy of a file that sync replaced"));
        rows.push(Line::default());
        if let Some(path) = sync.recovery.get(sync.selected - parked) {
            rows.extend(crate::theme::wrap(&Line::from(path.as_str()), area.width));
        }
    } else {
        rows.push(theme.detail("No parked conflicts"));
    }
    let rows: Vec<_> = rows.into_iter().take(usize::from(area.height)).collect();
    frame.render_widget(Paragraph::new(rows), area);
}

fn draw_overview(state: &State, frame: &mut Frame, area: Rect, wide: bool) {
    let theme = &state.shared.theme;
    let sync = &state.sync;
    if empty_overview(sync, state.shared.sync) {
        theme.empty(frame, area, "No remote configured - Esc goes back");
        return;
    }
    let (lines, first) = overview(sync, state.shared.sync, area.width, !wide);
    let height = usize::from(area.height);
    let scroll = if wide && sync.detail.is_some() {
        selection_scroll(sync, first, lines.len(), height)
    } else {
        sync.scroll.min(lines.len().saturating_sub(height))
    };
    let rows: Vec<_> = lines
        .iter()
        .map(String::as_str)
        .enumerate()
        .skip(scroll)
        .take(height)
        .map(|(i, text)| {
            if text == "Sync"
                || ["Pending documents", "Parked conflicts", "Recovery paths"]
                    .iter()
                    .any(|h| text.starts_with(h))
                    && (i < first
                        || i == first + sync.status.as_ref().map_or(0, |s| s.parked.len()))
            {
                let (name, count) = text
                    .split_once(" (")
                    .map_or((text, None), |(n, c)| (n, Some(format!("({c}"))));
                theme.heading(name, count, i == 0 || name == "Parked conflicts")
            } else if i >= first {
                theme.row(i == first + sync.selected, Line::from(text))
            } else {
                theme.row(false, Line::styled(text, theme.dim()))
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(rows), area);
}

fn empty_overview(sync: &SyncState, indicator: SyncIndicator) -> bool {
    sync.recovery.is_empty()
        && indicator == SyncIndicator::NoRemote
        && sync
            .status
            .as_ref()
            .is_none_or(|s| s.remote.is_none() && s.pending.is_empty() && s.parked.is_empty())
}

fn detail_header(meta: &noted_sync::Parked, ascii: bool) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("{}  {}", meta.path, meta.id));
    lines.push(format!("Parked at: {}", meta.at));
    lines.push(format!(
        "Base: {}",
        meta.base.map_or_else(|| "absent".into(), |h| h.to_string())
    ));
    lines.push(format!("Local: {}", meta.local));
    lines.push(format!("Remote: {}", meta.remote));
    for field in &meta.conflicts {
        lines.push(format!(
            "{}: {} {} {}",
            field.key,
            field.local.as_deref().unwrap_or("(removed)"),
            if ascii { "->" } else { "→" },
            field.remote.as_deref().unwrap_or("(removed)")
        ));
    }
    lines
}

fn detail_text(c: &ParkedContent, ascii: bool) -> String {
    let mut lines = detail_header(&c.meta, ascii);
    lines.push(format!(
        "Local (parked):\n{}",
        String::from_utf8_lossy(&c.local)
    ));
    lines.push(format!(
        "Remote (winner):\n{}",
        String::from_utf8_lossy(&c.remote)
    ));
    lines.join("\n")
}

// Where this key would actually scroll, and the first selectable overview row if present.
fn page_target(state: &State, down: bool) -> Option<(usize, Option<usize>)> {
    let sync = &state.sync;
    let (list, side) = areas(state);
    let area = match (&sync.detail, side) {
        (Some(_), Some(side)) => side,
        _ => list,
    };
    if area.is_empty() {
        return None;
    }
    let (lines, first) = if let Some(c) = &sync.detail {
        (
            detail_text(c, state.shared.theme.ascii).lines().count(),
            None,
        )
    } else if empty_overview(sync, state.shared.sync) {
        return None;
    } else {
        let (rows, first) = overview(sync, state.shared.sync, area.width, side.is_none());
        (rows.len(), Some(first))
    };
    let height = usize::from(area.height);
    let last = lines.saturating_sub(height);
    let current = sync.scroll.min(last);
    let step = (height - 1).max(1);
    let next = if down {
        (current + step).min(last)
    } else {
        current.saturating_sub(step)
    };
    (current != next).then_some((next, first))
}

// The first selectable row starts the parked list. The same physical rows drive
// navigation and drawing, including continuations of long recovery paths.
fn overview(
    sync: &SyncState,
    indicator: SyncIndicator,
    width: u16,
    hints: bool,
) -> (Vec<String>, usize) {
    let mut lines = Vec::new();
    let first;
    if let Some(status) = &sync.status {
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
        if sync.recovery.is_empty() {
            lines.push(String::new());
        }
        lines.push(format!("Pending documents ({})", status.pending.len()));
        lines.extend(status.pending.iter().map(ToString::to_string));
        if sync.recovery.is_empty() {
            lines.push(String::new());
        }
        lines.push(format!(
            "Parked conflicts ({}){}",
            status.parked.len(),
            if hints {
                "  Enter show  R restore  d drop"
            } else {
                ""
            }
        ));
        first = lines.len();
        for c in &status.parked {
            lines.push(format!("{}  {}", c.path, c.id));
        }
    } else {
        lines.push(
            if indicator == SyncIndicator::NoRemote {
                "No remote configured"
            } else {
                "Reading local status..."
            }
            .into(),
        );
        first = lines.len();
    }
    if !sync.recovery.is_empty() {
        lines.push(format!(
            "Recovery paths ({}){}",
            sync.recovery.len(),
            if hints { "  j/k scroll" } else { "" }
        ));
        for path in &sync.recovery {
            lines.extend(
                crate::theme::wrap(&Line::from(path.as_str()), width.saturating_sub(2))
                    .into_iter()
                    .map(|line| line.to_string()),
            );
        }
    }
    (lines, first)
}

/// Whether this view binds the action.
pub fn offers(state: &State, action: Action) -> bool {
    let sync = &state.sync;
    match action {
        Action::Open | Action::Restore | Action::Delete => sync.can_act_on_selection(),
        Action::PanLeft | Action::PanRight => sync.detail.is_some(),
        Action::PageUp | Action::PageDown => {
            page_target(state, action == Action::PageDown).is_some()
        }
        Action::Up | Action::Down | Action::First | Action::Last => {
            sync.status.as_ref().is_some_and(|s| !s.parked.is_empty()) || !sync.recovery.is_empty()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noted_core::{DocPath, Hash};

    #[test]
    fn paging_a_long_parked_version_reaches_its_last_line() {
        let mut state = State::default();
        crate::update(&mut state, Msg::Go(ViewId::Sync));
        state.shared.size = (40, 12);
        let local = b"line\n".repeat(usize::from(u16::MAX));
        let remote = b"last conflict line".to_vec();
        state.sync.detail = Some(Box::new(ParkedContent {
            meta: noted_sync::Parked {
                id: "conflict".into(),
                path: DocPath::config(),
                at: Timestamp::UNIX_EPOCH,
                base: None,
                local: Hash::of(&local),
                remote: Hash::of(&remote),
                conflicts: vec![],
            },
            local,
            remote,
        }));
        state.sync.scroll = usize::from(u16::MAX);
        assert!(offers(&state, Action::PageDown));
        assert!(!crate::app::render_to_string(&state, 40, 12).contains("last conflict line"));
        handle_key(&mut state, keymap::press("PgDn").unwrap());
        assert!(crate::app::render_to_string(&state, 40, 12).contains("last conflict line"));
        assert!(!offers(&state, Action::PageDown));
    }
}
