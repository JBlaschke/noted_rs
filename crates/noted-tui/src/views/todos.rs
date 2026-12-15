//! Filtered todo table and actions on the observed row.

use std::collections::BTreeMap;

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
use ratatui::{Frame, layout::Rect, style::Style, text::Line};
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
                "filter by tag",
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

// Reserve whole terminal cells, including the ellipsis, without splitting graphemes.
fn column(text: &str, width: usize, ellipsis: &str) -> String {
    let line = Line::from(text);
    let clipped = line.width() > width;
    let budget = width.saturating_sub(usize::from(clipped));
    let mut used = 0;
    let mut out = String::new();
    for g in line.styled_graphemes(Style::default()) {
        let n = g.symbol.width();
        if used + n > budget {
            break;
        }
        out.push_str(g.symbol);
        used += n;
    }
    if clipped && width > 0 {
        out.push_str(ellipsis);
        used += 1;
    }
    out.push_str(&" ".repeat(width - used));
    out
}

/// Draws the active query and its visible rows using terminal-cell widths.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    let table = &state.todos;
    let theme = &state.shared.theme;
    let mut tabs = TABS
        .iter()
        .map(|tab| {
            if *tab == table.filter.view {
                format!("[{tab:?}]")
            } else {
                format!("{tab:?}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    tabs.push_str(&format!("  sort: {}", table.filter.sort.as_str()));
    if let Some(tag) = &table.filter.tag {
        tabs.push_str(&format!("  #{tag}"));
    }
    let mut lines = vec![Line::from(tabs)];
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
    let format_row = |cells: [&str; 7]| {
        let mut remaining = width;
        let mut parts = vec![];
        for (cell, w) in cells
            .into_iter()
            .zip(widths)
            .take(if compact { 4 } else { 7 })
        {
            if remaining == 0 {
                break;
            }
            let w = w.min(remaining);
            parts.push(column(cell, w, theme.ellipsis()));
            remaining = remaining.saturating_sub(w + 1);
        }
        parts.join(" ")
    };
    lines.push(theme.row(
        false,
        Line::from(format_row([
            "", "Title", "Bar", "Done", "Stage", "Due", "Tags",
        ])),
    ));
    let rows = state.shared.index.todos(&table.filter);
    let pos = selected(&rows, table.selected);
    let details = if compact && area.height >= 6 {
        rows.get(pos).and_then(|id| state.shared.index.get(id))
    } else {
        None
    };
    let count = usize::from(
        area.height
            .saturating_sub(if details.is_some() { 5 } else { 2 }),
    );
    if rows.is_empty() {
        lines.push(Line::from("no matching todos"));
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
        let text = format_row([
            theme.todo(t.state, t.active, t.blocked),
            &e.title,
            &progress::bar(e.progress, progress::CELLS, theme),
            &progress::label(e.progress),
            t.current_stage.as_deref().unwrap_or(""),
            &t.due.map(|date| date.to_string()).unwrap_or_default(),
            &e.tags.join(", "),
        ]);
        lines.push(theme.row(i == pos, Line::from(text)));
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
            format!("Tags: {}", entry.tags.join(", ")),
        ] {
            lines.push(Line::from(column(&field, width, theme.ellipsis())));
        }
    }
    frame.render_widget(ratatui::widgets::Paragraph::new(lines), area);
}
