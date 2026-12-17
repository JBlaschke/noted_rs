//! Filtered todo table and actions on the observed row.

use crate::widgets::panel::Panel;
use std::collections::{BTreeMap, VecDeque};

use crate::app::{Effect, ItemLoaded, Message, Msg, ObservedIndex, OpRequest, State, ViewId};
use crate::keymap::{self, Action};
use crate::widgets::{
    progress,
    prompt::{Answer, Prompt},
};
use noted_core::{
    Expect, Hash, ItemId, StageStatus, TodoFilter, TodoSort, TodoState, TodoView,
    ops::{DeleteMode, ItemPatch},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
};
use unicode_width::UnicodeWidthStr;

const VIEW: ViewId = ViewId::Todos;
const TABS: [TodoView; 5] = [
    TodoView::Active,
    TodoView::Blocked,
    TodoView::Open,
    TodoView::Done,
    TodoView::All,
];

#[derive(Clone, Debug)]
enum Pending {
    Cancel(ItemId, Hash, bool),
    Rename(ItemId, Hash),
    Delete(ItemId, ObservedIndex),
    Stage(ItemId, Hash, String),
}

#[derive(Clone, Debug)]
struct Tick {
    hash: Hash,
    submitted: bool,
}

/// Table query, selection and targets retained across store refreshes.
#[derive(Clone, Debug, Default)]
pub struct TodosState {
    filter: TodoFilter,
    selected: Option<ItemId>,
    ticks: BTreeMap<ItemId, Tick>,
    status_lookup: Option<(ItemId, Hash)>,
    pending: Option<Pending>,
    failed: VecDeque<super::board::Draft<Pending>>,
}
impl TodosState {
    pub(crate) fn tab(&self) -> TodoView {
        self.filter.view
    }

    pub(crate) const READY: bool = true;
}

fn selected(rows: &[ItemId], id: Option<ItemId>) -> usize {
    rows.iter().position(|row| Some(*row) == id).unwrap_or(0)
}
fn op(request: OpRequest) -> Effect {
    Effect::Op {
        owner: VIEW,
        request: Box::new(request),
    }
}
fn stage_op(id: ItemId, hash: Hash, stage: String, status: StageStatus) -> Effect {
    op(OpRequest::SetStage {
        id,
        expect: Expect::Hash(hash),
        stage,
        status,
    })
}

/// Handles table keys, guarded stage loads and prompt answers.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    let effects = handle_message(state, msg);
    if state.view == VIEW
        && state.prompt.is_none()
        && let Some(draft) = state.todos.failed.pop_front()
    {
        state.todos.pending = Some(draft.pending);
        state.prompt = Some(draft.prompt);
    }
    effects
}
fn handle_message(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    match msg {
        Msg::Key(key) => act(state, keymap::action(VIEW, *key)?),
        Msg::Reloaded(_) => {
            let rows = state.shared.index.todos(&state.todos.filter);
            state.todos.selected = rows.get(selected(&rows, state.todos.selected)).copied();
            let current = |id: &ItemId, hash: Hash| {
                state
                    .shared
                    .index
                    .get(id)
                    .is_some_and(|entry| entry.hash == hash)
            };
            state.todos.ticks.retain(|id, tick| current(id, tick.hash));
            state.todos.status_lookup = state
                .todos
                .status_lookup
                .filter(|(id, hash)| Some(*id) == state.todos.selected && current(id, *hash));
            None
        }
        Msg::ItemLoaded(reply) => stage_loaded(state, reply),
        Msg::OpDone(done) if done.owner == VIEW && done.result.is_err() => {
            if let OpRequest::Update {
                id,
                expect: Expect::Hash(hash),
                patch,
            } = &done.request
                && let Some(text) = &patch.title
            {
                state.todos.failed.push_back(super::board::Draft {
                    pending: Pending::Rename(*id, *hash),
                    prompt: Prompt::line(VIEW, "rename", "rename todo", text),
                });
            }
            if let OpRequest::SetStage {
                id,
                expect: Expect::Hash(hash),
                status: StageStatus::Done,
                ..
            } = &done.request
                && state
                    .todos
                    .ticks
                    .get(id)
                    .is_some_and(|tick| tick.submitted && tick.hash == *hash)
            {
                state.todos.ticks.remove(id);
            }
            None
        }
        Msg::Go(_) | Msg::OpenItem(_) | Msg::Back | Msg::Quit => {
            state.todos.status_lookup = None;
            None
        }
        Msg::PromptDone {
            tag: "tag",
            answer: Answer::Text(text),
            ..
        } => {
            state.todos.filter.tag = (!text.trim().is_empty()).then(|| text.trim().to_owned());
            None
        }
        Msg::PromptDone { answer, .. } => {
            let effect = match (state.todos.pending.take()?, answer) {
                (Pending::Cancel(id, hash, cancelled), Answer::Yes) => {
                    op(OpRequest::SetCancelled {
                        id,
                        expect: Expect::Hash(hash),
                        cancelled,
                    })
                }
                (Pending::Rename(id, hash), Answer::Text(title)) => op(OpRequest::Update {
                    id,
                    expect: Expect::Hash(hash),
                    patch: ItemPatch {
                        title: Some(title.clone()),
                        ..Default::default()
                    },
                }),
                (Pending::Delete(id, observed), Answer::Yes) => op(OpRequest::Delete {
                    id,
                    observed,
                    mode: DeleteMode::Subtree,
                }),
                (Pending::Stage(id, hash, stage), Answer::Choice(n)) => {
                    stage_op(id, hash, stage, *StageStatus::ALL.get(*n)?)
                }
                _ => return None,
            };
            Some(vec![effect])
        }
        _ => None,
    }
}

fn stage_loaded(state: &mut State, reply: &ItemLoaded) -> Option<Vec<Effect>> {
    let id = reply.id;
    let table = &mut state.todos;
    let tick_hash = table
        .ticks
        .get(&id)
        .filter(|tick| !tick.submitted)
        .map(|tick| tick.hash);
    let status = table.status_lookup.filter(|(target, _)| *target == id);
    let hash = tick_hash.or(status.map(|(_, hash)| hash))?;
    let detail = match &reply.result {
        Ok(detail) if detail.hash == hash && detail.item.id == id => detail,
        Ok(_) => {
            // Replies are broadcast without request IDs. An old version must not
            // consume a newer request; the reload drops observations no longer current.
            state.shared.message = Some(Message::error("item changed; refreshing"));
            return Some(vec![Effect::Reload]);
        }
        Err(error) => {
            if tick_hash.is_some() {
                table.ticks.remove(&id);
            }
            if status.is_some() {
                table.status_lookup = None;
            }
            state.shared.message = Some(Message::error(error));
            return Some(vec![Effect::Reload]);
        }
    };
    if status.is_some() {
        table.status_lookup = None;
    }
    if tick_hash.is_some() {
        table.ticks.remove(&id);
    }
    let todo = detail.item.todo.as_ref()?;
    let mut effects = vec![];
    if tick_hash.is_some()
        && todo.derived_state() != TodoState::Cancelled
        && let Some(stage) = todo.next_stage()
    {
        table.ticks.insert(
            id,
            Tick {
                hash,
                submitted: true,
            },
        );
        effects.push(stage_op(id, hash, stage.id.clone(), StageStatus::Done));
    }
    if status == Some((id, hash))
        && table.selected == Some(id)
        && state.view == VIEW
        && state.prompt.is_none()
        && let Some(stage) = todo.next_stage().or_else(|| todo.stages.last())
    {
        table.pending = Some(Pending::Stage(id, hash, stage.id.clone()));
        state.prompt = Some(Prompt::choice(
            VIEW,
            "status",
            &format!("status: {}", stage.name),
            StageStatus::ALL.iter().map(ToString::to_string).collect(),
            StageStatus::ALL
                .iter()
                .position(|s| *s == stage.status)
                .unwrap_or(0),
        ));
    }
    Some(effects)
}

fn act(state: &mut State, action: Action) -> Option<Vec<Effect>> {
    if matches!(action, Action::Tick | Action::SetStatus) && !offers(state, action) {
        return Some(vec![]);
    }
    let table = &mut state.todos;
    table.status_lookup = None;
    let rows = state.shared.index.todos(&table.filter);
    let row = selected(&rows, table.selected);
    match action {
        Action::NextTab | Action::PrevTab => {
            let tab = TABS
                .iter()
                .position(|v| *v == table.filter.view)
                .unwrap_or(0);
            let step = if action == Action::NextTab {
                1
            } else {
                TABS.len() - 1
            };
            table.filter.view = TABS[(tab + step) % TABS.len()];
            table.selected = None;
        }
        Action::Sort => {
            table.filter.sort = match table.filter.sort {
                TodoSort::Due => TodoSort::Updated,
                TodoSort::Updated => TodoSort::Tree,
                TodoSort::Tree => TodoSort::Due,
            }
        }
        Action::FilterTag => {
            state.prompt = Some(Prompt::line(
                VIEW,
                "tag",
                "filter by label",
                table.filter.tag.as_deref().unwrap_or(""),
            ))
        }
        Action::Up | Action::Down | Action::First | Action::Last => {
            let last = rows.len().saturating_sub(1);
            let next = match action {
                Action::First => 0,
                Action::Last => last,
                Action::Up => row.saturating_sub(1),
                _ => (row + 1).min(last),
            };
            table.selected = rows.get(next).copied();
        }
        _ => {
            let id = *rows.get(row)?;
            let entry = state.shared.index.get(&id)?;
            table.selected = Some(id);
            match action {
                Action::Open => return Some(vec![Effect::Msg(Box::new(Msg::OpenItem(id)))]),
                Action::Edit => {
                    return Some(vec![Effect::Msg(Box::new(Msg::OpenEditor(id, entry.hash)))]);
                }
                Action::ExternalEdit => return Some(vec![Effect::Edit(id, entry.hash)]),
                Action::CopyLink => return Some(vec![Effect::Copy(format!("noted:{id}"))]),
                Action::Tick => {
                    if table.ticks.contains_key(&id) {
                        return Some(vec![]);
                    }
                    table.ticks.insert(
                        id,
                        Tick {
                            hash: entry.hash,
                            submitted: false,
                        },
                    );
                    return Some(vec![Effect::LoadItem(id)]);
                }
                Action::SetStatus => {
                    table.status_lookup = Some((id, entry.hash));
                    return Some(vec![Effect::LoadItem(id)]);
                }
                Action::CancelReopen => {
                    let cancelled = entry.todo.as_ref()?.state != TodoState::Cancelled;
                    table.pending = Some(Pending::Cancel(id, entry.hash, cancelled));
                    state.prompt = Some(Prompt::confirm(
                        VIEW,
                        "cancel",
                        if cancelled {
                            "cancel todo?"
                        } else {
                            "reopen todo?"
                        },
                    ));
                }
                Action::Rename => {
                    table.pending = Some(Pending::Rename(id, entry.hash));
                    state.prompt = Some(Prompt::line(VIEW, "rename", "rename todo", &entry.title));
                }
                Action::Delete => {
                    table.pending = Some(Pending::Delete(
                        id,
                        ObservedIndex(state.shared.index.clone()),
                    ));
                    state.prompt = Some(Prompt::confirm(
                        VIEW,
                        "delete",
                        &format!("delete {} and its subtree?", entry.title),
                    ));
                }
                _ => return None,
            }
        }
    }
    Some(vec![])
}

/// Draws the active query and its visible rows using terminal-cell widths.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    let table = &state.todos;
    let theme = &state.shared.theme;
    let rows = state.shared.index.todos(&table.filter);
    let area = Panel::new(
        "Todos",
        Some(rows.len().to_string()),
        state.prompt.is_none(),
    )
    .draw(theme, frame, area);
    let mut tabs = Line::default();
    for (tab, label) in TABS
        .iter()
        .zip(["Active", "Blocked", "Open", "Done", "All"])
    {
        if !tabs.spans.is_empty() {
            tabs.push_span(Span::styled(theme.separator(), theme.dim()));
        }
        tabs.push_span(theme.tab(label, *tab == table.filter.view));
    }
    tabs.push_span(Span::styled(
        format!("  sort: {}", table.filter.sort.as_str()),
        theme.dim(),
    ));
    if let Some(tag) = &table.filter.tag {
        tabs.push_span(Span::styled(format!("  #{tag}"), theme.dim()));
    }
    let mut lines = vec![tabs];
    let width = usize::from(area.width.saturating_sub(2));
    let compact = state.shared.size.0 < 80;
    let glyph_width = if theme.ascii { 3 } else { 1 };
    let title = if compact {
        width.saturating_sub(glyph_width + usize::from(progress::CELLS) + 7 + 3)
    } else {
        width / 3
    }
    .max(1);
    let widths = [
        glyph_width,
        title,
        usize::from(progress::CELLS),
        7,
        (width / 6).max(1),
        10,
        width,
    ];
    let format_row = |cells: [&str; 7], styles: [Style; 7], widths: [usize; 7]| {
        let mut remaining = width;
        let mut parts = vec![];
        for ((cell, w), style) in
            cells
                .into_iter()
                .zip(widths)
                .zip(styles)
                .take(if compact { 4 } else { 7 })
        {
            if remaining == 0 {
                break;
            }
            let w = w.min(remaining);
            if !parts.is_empty() {
                parts.push(Span::raw(" "));
            }
            let label = theme.truncate(cell, w);
            let pad = w - label.width();
            parts.push(Span::styled(label, style));
            parts.push(Span::raw(" ".repeat(pad)));
            remaining = remaining.saturating_sub(w + 1);
        }
        Line::from(parts)
    };
    let mut headings = widths;
    headings[2] += 3;
    headings[3] -= 3;
    lines.push(theme.row(
        false,
        format_row(
            ["", "Title", "Progress", "", "Stage", "Due", "Labels"],
            [theme.dim(); 7],
            headings,
        ),
    ));
    let pos = selected(&rows, table.selected);
    let details = if compact && area.height >= 4 {
        rows.get(pos).and_then(|id| state.shared.index.get(id))
    } else {
        None
    };
    let height = usize::from(area.height);
    if details.is_some() {
        // Keep the selected todo and its three metadata rows before spending space on headings.
        lines.truncate(height.saturating_sub(4));
    }
    let count = height.saturating_sub(lines.len() + if details.is_some() { 3 } else { 0 });
    if rows.is_empty() {
        let hint = if state
            .shared
            .index
            .entries()
            .iter()
            .any(|e| e.todo.is_some())
        {
            "no matching todos"
        } else {
            "No todos yet - t in Tree adds one"
        };
        frame.render_widget(ratatui::widgets::Paragraph::new(lines), area);
        theme.empty(frame, area, hint);
        return;
    }
    for (i, id) in rows
        .iter()
        .enumerate()
        .skip((pos + 1).saturating_sub(count))
        .take(count)
    {
        let Some(e) = state.shared.index.get(id) else {
            continue;
        };
        let Some(t) = &e.todo else { continue };
        let overdue = t.due.is_some_and(|d| d < state.shared.today());
        let glyph = theme.glyph(e);
        let text = format_row(
            [
                glyph.content.as_ref(),
                &e.title,
                &progress::bar(e.progress, progress::CELLS, theme),
                &progress::label(e.progress),
                t.current_stage.as_deref().unwrap_or(""),
                &t.due.map(|date| date.to_string()).unwrap_or_default(),
                &e.tags.join(", "),
            ],
            [
                glyph.style,
                Style::default(),
                theme.dim(),
                theme.dim(),
                Style::default(),
                theme.due(overdue),
                theme.dim(),
            ],
            widths,
        );
        lines.push(theme.row(i == pos, text));
    }
    if let Some(entry) = details
        && let Some(todo) = &entry.todo
    {
        for field in [
            format!("Stage: {}", todo.current_stage.as_deref().unwrap_or("-")),
            format!(
                "Due: {}",
                todo.due.map_or_else(|| "-".into(), |d| d.to_string())
            ),
            format!("Labels: {}", entry.tags.join(", ")),
        ] {
            let overdue =
                field.starts_with("Due:") && todo.due.is_some_and(|d| d < state.shared.today());
            lines.push(theme.detail(Span::styled(
                theme.truncate(&field, width.saturating_sub(3)),
                theme.due(overdue),
            )));
        }
    }
    frame.render_widget(ratatui::widgets::Paragraph::new(lines), area);
}

/// Whether the current query and selected row support an action.
pub fn offers(state: &State, action: Action) -> bool {
    use Action::*;
    let rows = state.shared.index.todos(&state.todos.filter);
    let row = selected(&rows, state.todos.selected);
    match action {
        NextTab | PrevTab | Sort | FilterTag => true,
        Up | First => row > 0,
        Down | Last => row + 1 < rows.len(),
        Tick => rows.get(row).is_some_and(|id| {
            !state.todos.ticks.contains_key(id)
                && state
                    .shared
                    .index
                    .get(id)
                    .and_then(|e| e.todo.as_ref())
                    .is_some_and(|t| {
                        t.state == TodoState::Open
                            && t.current_stage.is_some()
                            && t.waits_for.is_empty()
                    })
        }),
        SetStatus => rows
            .get(row)
            .and_then(|id| state.shared.index.get(id))
            .is_some_and(|e| e.progress.total > 0),
        Open | Rename | Edit | ExternalEdit | CopyLink | Delete | CancelReopen => !rows.is_empty(),
        _ => false,
    }
}
