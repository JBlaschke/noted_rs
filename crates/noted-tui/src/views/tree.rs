//! Expandable item tree and preview (§9).

use crate::app::{Effect, ItemDetail, Message, Msg, ObservedIndex, OpRequest, State, ViewId};
use crate::keymap::{self, Action};
use crate::widgets::panel::Panel;
use crate::widgets::{
    progress,
    prompt::{Answer, Prompt},
};
use noted_core::ops::{DeleteMode, ItemPatch, NewItem, Placement};
use noted_core::{Expect, Index, ItemId, Kind, StageStatus, TodoState};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::Paragraph,
};
use std::collections::HashSet;

const TREE: ViewId = ViewId::Tree;

/// Tree selection, expansion, preview and the choices offered by the current prompt.
#[derive(Debug, Clone, Default)]
pub struct TreeState {
    selected: Option<ItemId>,
    expanded: HashSet<ItemId>,
    detail: Option<ItemDetail>,
    pending: Option<Pending>,
}
impl TreeState {
    pub(crate) const READY: bool = true;
}

#[derive(Debug, Clone)]
enum Pending {
    Create(ObservedIndex, NewItem),
    Workflow(ObservedIndex, NewItem, Vec<String>),
    Rename(ItemId, Expect),
    Move(ObservedIndex, ItemId, Vec<Option<ItemId>>),
    Delete(ObservedIndex, ItemId),
    Links(Vec<Effect>),
    Cancel(ItemId, Expect, bool),
}

/// Visible item ids and indentation. Lost roots follow the healthy forest at depth one.
fn rows(index: &Index, expanded: &HashSet<ItemId>) -> Vec<(ItemId, usize)> {
    let mut rows = Vec::new();
    let mut stack: Vec<_> = index.lost().iter().rev().map(|id| (*id, 1)).collect();
    stack.extend(index.roots().iter().rev().map(|id| (*id, 0)));
    while let Some((id, depth)) = stack.pop() {
        rows.push((id, depth));
        if expanded.contains(&id) {
            stack.extend(
                index
                    .children(&id)
                    .iter()
                    .rev()
                    .map(|child| (*child, depth + 1)),
            );
        }
    }
    rows
}

fn selection(state: &State) -> Option<ItemId> {
    state.tree.selected.or_else(|| {
        state
            .shared
            .index
            .roots()
            .first()
            .or(state.shared.index.lost().first())
            .copied()
    })
}

fn select(state: &mut State, id: Option<ItemId>) -> Vec<Effect> {
    state.tree.selected = id;
    if state.tree.detail.as_ref().is_some_and(|d| {
        Some(d.item.id) == id
            && state
                .shared
                .index
                .get(&d.item.id)
                .is_some_and(|e| e.hash == d.hash)
    }) {
        return vec![];
    }
    state.tree.detail = None;
    id.into_iter().map(Effect::LoadItem).collect()
}

/// Reacts to tree keys, prompt answers and store snapshots without doing I/O.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    match msg {
        Msg::Reloaded(_) => {
            let index = &state.shared.index;
            state.tree.expanded.retain(|id| index.get(id).is_some());
            state.tree.selected = state.tree.selected.filter(|id| index.get(id).is_some());
            let id = selection(state);
            if let Some(id) = id {
                state.tree.expanded.extend(index.ancestors(&id));
            }
            Some(select(state, id))
        }
        Msg::ItemLoaded(reply) if Some(reply.id) == selection(state) => {
            state.tree.detail = reply
                .result
                .as_ref()
                .ok()
                .filter(|d| {
                    state
                        .shared
                        .index
                        .get(&reply.id)
                        .is_some_and(|e| e.hash == d.hash)
                })
                .cloned();
            if let Err(error) = &reply.result {
                state.shared.message = Some(Message::error(error));
            }
            Some(vec![])
        }
        Msg::OpDone(done) if done.owner == TREE => {
            if let Ok(result) = &done.result
                && let Some(id) = result.created
            {
                state.tree.selected = Some(id);
            }
            Some(vec![])
        }
        Msg::PromptDone { answer, .. } => Some(answer_prompt(state, answer).into_iter().collect()),
        Msg::Key(key) => Some(act(state, keymap::action(TREE, *key)?)),
        _ => None,
    }
}

fn op(request: OpRequest) -> Effect {
    Effect::Op {
        owner: TREE,
        request: Box::new(request),
    }
}
fn ask(state: &mut State, prompt: Prompt, pending: Pending) {
    state.prompt = Some(prompt);
    state.tree.pending = Some(pending);
}
fn title_prompt(state: &mut State, observed: ObservedIndex, new: NewItem) {
    ask(
        state,
        Prompt::line(TREE, "create", "new item title", ""),
        Pending::Create(observed, new),
    );
}
fn answer_prompt(state: &mut State, answer: &Answer) -> Option<Effect> {
    match (state.tree.pending.take()?, answer) {
        (Pending::Create(index, mut new), Answer::Text(title)) => {
            new.title = title.clone();
            Some(op(OpRequest::Create(index, new)))
        }
        (Pending::Workflow(index, mut new, options), Answer::Choice(n)) => {
            new.workflow = Some(options.get(*n)?.clone());
            title_prompt(state, index, new);
            None
        }
        (Pending::Rename(id, expect), Answer::Text(title)) => Some(op(OpRequest::Update {
            id,
            expect,
            patch: ItemPatch {
                title: Some(title.clone()),
                ..Default::default()
            },
        })),
        (Pending::Move(observed, id, parents), Answer::Choice(n)) => Some(op(OpRequest::Move {
            id,
            expect: Expect::Hash(observed.0.get(&id)?.hash),
            to: Placement::Last(*parents.get(*n)?),
            observed,
        })),
        (Pending::Delete(observed, id), Answer::Yes) => Some(op(OpRequest::Delete {
            observed,
            id,
            mode: DeleteMode::Subtree,
        })),
        (Pending::Cancel(id, expect, cancelled), Answer::Yes) => {
            Some(op(OpRequest::SetCancelled {
                id,
                expect,
                cancelled,
            }))
        }
        (Pending::Links(links), Answer::Choice(n)) => links.get(*n).cloned(),
        _ => None,
    }
}

fn act(state: &mut State, action: Action) -> Vec<Effect> {
    let observed = ObservedIndex(state.shared.index.clone());
    let index = &observed.0;
    let selected = selection(state);
    state.tree.selected = selected;
    if matches!(
        action,
        Action::AddSibling | Action::AddChild | Action::AddTodo | Action::AddChildTodo
    ) {
        let place = match (action, selected) {
            (Action::AddChild | Action::AddChildTodo, _) => Placement::Last(selected),
            (_, Some(id)) => Placement::After(id),
            _ => Placement::Last(None),
        };
        let new = NewItem {
            place,
            ..Default::default()
        };
        if matches!(action, Action::AddTodo | Action::AddChildTodo) {
            let options: Vec<_> = state
                .shared
                .workflows
                .iter()
                .map(|(slug, _)| slug.clone())
                .collect();
            if options.is_empty() {
                state.shared.message = Some(Message::error("no readable workflows"));
                return vec![];
            }
            let default = options
                .iter()
                .position(|s| s == &state.shared.default_workflow)
                .unwrap_or(0);
            ask(
                state,
                Prompt::choice(
                    TREE,
                    "workflow",
                    "choose workflow",
                    options.clone(),
                    default,
                ),
                Pending::Workflow(
                    observed,
                    NewItem {
                        kind: Kind::Todo,
                        ..new
                    },
                    options,
                ),
            );
        } else {
            title_prompt(state, observed, new);
        }
        return vec![];
    }
    let Some(id) = selected else { return vec![] };
    let Some(entry) = index.get(&id) else {
        return vec![];
    };
    let expect = Expect::Hash(entry.hash);
    match action {
        Action::Down | Action::Up | Action::First | Action::Last => {
            let visible = rows(index, &state.tree.expanded);
            let n = visible.iter().position(|r| r.0 == id).unwrap_or(0);
            let last = visible.len().saturating_sub(1);
            let next = match action {
                Action::Down => (n + 1).min(last),
                Action::Up => n.saturating_sub(1),
                Action::First => 0,
                _ => last,
            };
            return select(state, visible.get(next).map(|r| r.0));
        }
        Action::Expand => {
            if !index.children(&id).is_empty() {
                state.tree.expanded.insert(id);
            }
        }
        Action::Collapse => {
            if !state.tree.expanded.remove(&id)
                && let Some(parent) = index.ancestors(&id).last()
            {
                return select(state, Some(*parent));
            }
        }
        Action::Open => return vec![Effect::Msg(Box::new(Msg::OpenItem(id)))],
        Action::Edit => return vec![Effect::Msg(Box::new(Msg::OpenEditor(id, entry.hash)))],
        Action::ExternalEdit => return vec![Effect::Edit(id, entry.hash)],
        Action::CopyLink => return vec![Effect::Copy(format!("noted:{id}"))],
        Action::Rename => ask(
            state,
            Prompt::line(TREE, "rename", "rename item", &entry.title),
            Pending::Rename(id, expect),
        ),
        Action::CancelReopen => {
            if let Some(todo) = &entry.todo {
                let cancel = todo.state != TodoState::Cancelled;
                let verb = if cancel { "cancel" } else { "reopen" };
                ask(
                    state,
                    Prompt::confirm(TREE, "cancel", &format!("{verb} {}?", entry.title)),
                    Pending::Cancel(id, expect, cancel),
                );
            }
        }
        Action::Delete => ask(
            state,
            Prompt::confirm(
                TREE,
                "delete",
                &format!("delete {} and its descendants?", entry.title),
            ),
            Pending::Delete(observed, id),
        ),
        Action::Move => {
            let mut parents = vec![None];
            let mut labels = vec!["(root)".into()];
            for candidate in index.entries() {
                if candidate.id != id && !index.ancestors(&candidate.id).contains(&id) {
                    parents.push(Some(candidate.id));
                    labels.push(format!("{} ({})", candidate.title, candidate.id));
                }
            }
            ask(
                state,
                Prompt::choice(TREE, "move", "new parent", labels, 0),
                Pending::Move(observed, id, parents),
            );
        }
        Action::ReorderUp | Action::ReorderDown => {
            let siblings = entry.parent.map_or(index.roots(), |p| index.children(&p));
            if let Some(n) = siblings.iter().position(|s| *s == id) {
                let to = if action == Action::ReorderUp {
                    n.checked_sub(1).map(|i| Placement::Before(siblings[i]))
                } else {
                    siblings.get(n + 1).copied().map(Placement::After)
                };
                if let Some(to) = to {
                    return vec![op(OpRequest::Move {
                        observed,
                        id,
                        to,
                        expect,
                    })];
                }
            }
        }
        Action::Tick | Action::OpenLink => {
            let Some(detail) = state
                .tree
                .detail
                .as_ref()
                .filter(|d| d.item.id == id && d.hash == entry.hash)
            else {
                state.shared.message = Some(Message::notice("loading item; try again"));
                return vec![Effect::LoadItem(id)];
            };
            if action == Action::OpenLink {
                let (labels, actions) = links(detail);
                if actions.len() <= 1 {
                    return actions;
                }
                ask(
                    state,
                    Prompt::choice(TREE, "link", "open link", labels, 0),
                    Pending::Links(actions),
                );
                return vec![];
            }
            if let Some(todo) = &detail.item.todo
                && todo.derived_state() != TodoState::Cancelled
                && let Some(stage) = todo.next_stage()
            {
                return vec![op(OpRequest::SetStage {
                    id,
                    stage: stage.id.clone(),
                    expect,
                    status: StageStatus::Done,
                })];
            }
        }
        _ => (),
    }
    vec![]
}

fn links(detail: &ItemDetail) -> (Vec<String>, Vec<Effect>) {
    let item = &detail.item;
    let body = noted_core::index::links::extract(&item.body);
    let mut labels = vec![];
    let mut actions = vec![];
    for r in &item.resources {
        let label = r.title.as_deref().unwrap_or(&r.url);
        if let Some(hash) = r.archive {
            labels.push(format!("{label} (archived copy)"));
            actions.push(Effect::OpenBlob(hash));
        }
        labels.push(label.to_owned());
        actions.push(Effect::OpenUrl(r.url.clone()));
    }
    for url in body.urls {
        if !item.resources.iter().any(|r| r.url == url) {
            labels.push(url.clone());
            actions.push(Effect::OpenUrl(url));
        }
    }
    for id in body.items {
        labels.push(format!("noted:{id}"));
        actions.push(Effect::Msg(Box::new(Msg::OpenItem(id))));
    }
    (labels, actions)
}

/// Draws visible rows, keeping the selected row on screen, and an optional item preview.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    let shared = &state.shared;
    let theme = &shared.theme;
    let visible = rows(&shared.index, &state.tree.expanded);
    let tree_area = if frame.area().width >= 70 && !visible.is_empty() {
        // At the split threshold leave room for the ASCII stage glyph and its name.
        // On a large screen give the extra space to the wrapped Markdown preview.
        let tree_width = (u32::from(area.width) * 56 / 100) as u16;
        let tree_width = tree_width.min(50).min(area.width.saturating_sub(32));
        let [tree, preview] =
            Layout::horizontal([Constraint::Length(tree_width), Constraint::Fill(1)]).areas(area);
        let title = state
            .tree
            .detail
            .as_ref()
            .map_or("Preview", |d| d.item.title.as_str());
        let preview = Panel::new(title, None, false).draw(theme, frame, preview);
        if let Some(detail) = &state.tree.detail {
            let mut content = Vec::new();
            if let Some(todo) = &detail.item.todo {
                for stage in &todo.stages {
                    content.push(Line::from(vec![
                        Span::styled(theme.stage(stage.status), theme.status(stage.status)),
                        Span::raw(format!(" {}", stage.name)),
                    ]));
                }
                content.push(Line::default());
            }
            content.extend(crate::widgets::markdown::render(
                &detail.item.body,
                &shared.index,
                theme,
                preview.width,
                &mut shared.budget(),
            ));
            frame.render_widget(Paragraph::new(content), preview);
        }
        tree
    } else {
        area
    };
    let list = Panel::new(
        "Tree",
        Some(shared.index.roots().len().to_string()),
        state.prompt.is_none(),
    )
    .draw(theme, frame, tree_area);
    if visible.is_empty() {
        theme.empty(frame, list, "No items yet - a adds one");
        return;
    }
    let mut lines = Vec::new();
    let mut cursor = 0;
    let selected = selection(state);
    let width = usize::from(list.width);
    let glyph_columns = if theme.ascii { 3 } else { 1 };
    let mut widest = 0;
    let mut cap = width.saturating_sub(2);
    for (id, depth) in &visible {
        if let Some(entry) = shared.index.get(id) {
            let indent = (depth * 2).min(width / 3);
            widest =
                widest.max(indent + 3 + glyph_columns + Line::from(entry.title.as_str()).width());
            cap =
                cap.min(width.saturating_sub(2 + Line::from(progress_text(state, entry)).width()));
        }
    }
    let bar_column = widest.min(cap);
    for (id, depth) in visible {
        if shared.index.lost().first() == Some(&id) {
            lines.push(theme.heading("Lost and found", None, false));
        }
        if selected == Some(id) {
            cursor = lines.len();
        }
        if let Some(line) = tree_line(state, id, depth, width, bar_column, selected == Some(id)) {
            lines.push(line);
        }
    }
    let skip = (cursor + 1)
        .saturating_sub(usize::from(list.height))
        .min(lines.len());
    frame.render_widget(Paragraph::new(lines.split_off(skip)), list);
}

fn tree_line(
    state: &State,
    id: ItemId,
    depth: usize,
    width: usize,
    bar_column: usize,
    selected: bool,
) -> Option<Line<'_>> {
    let index = &state.shared.index;
    let theme = &state.shared.theme;
    let e = index.get(&id)?;
    let expanded = (!index.children(&id).is_empty()).then(|| state.tree.expanded.contains(&id));
    let mut line = Line::from(vec![
        Span::raw(" ".repeat((depth * 2).min(width / 3))),
        Span::styled(theme.fold(expanded), theme.dim()),
        Span::raw(" "),
        theme.glyph(e),
        Span::raw(if theme.ascii && e.todo.is_none() {
            "   "
        } else {
            " "
        }),
    ]);
    let counts = progress_text(state, e);
    let space = width.saturating_sub(2 + line.width() + Line::from(counts.as_str()).width());
    line.push_span(theme.truncate(&e.title, space.min(bar_column.saturating_sub(line.width()))));
    if !counts.is_empty() {
        line.push_span(" ".repeat(bar_column.saturating_sub(line.width())));
        line.push_span(Span::styled(counts, theme.dim()));
    }
    if let Some(date) = e.todo.as_ref().and_then(|t| t.due)
        && width >= line.width() + 14
    {
        line.push_span(Span::styled(
            format!("  {date}"),
            theme.due(date < state.shared.today()),
        ));
    }
    for tag in &e.tags {
        let available = width.saturating_sub(3 + line.width());
        if available == 0 {
            break;
        }
        line.push_span(" ");
        line.push_span(Span::styled(
            theme.truncate(tag, available),
            theme.label(state.shared.config.labels.get(tag)),
        ));
    }
    Some(theme.row(selected, line))
}

fn progress_text(state: &State, e: &noted_core::Entry) -> String {
    let theme = &state.shared.theme;
    let total = state.shared.index.rollup(&e.id);
    let own = if e.todo.is_some() { e.progress } else { total };
    let mut counts = String::new();
    if !own.is_empty() {
        counts = format!(
            " {} {}",
            progress::bar(own, progress::CELLS, theme),
            progress::label(own)
        );
    }
    if e.todo.is_some() && !total.is_empty() && total != own {
        counts.push_str(&format!(
            " tree {} {}",
            progress::bar(total, progress::CELLS, theme),
            progress::label(total)
        ));
    }
    counts
}

/// Whether this view binds the action.
pub fn offers(state: &State, action: Action) -> bool {
    let entry = selection(state).and_then(|id| state.shared.index.get(&id));
    let index = &state.shared.index;
    match action {
        Action::AddSibling => true,
        Action::AddChild => entry.is_some(),
        Action::AddTodo => !state.shared.workflows.is_empty(),
        Action::AddChildTodo => entry.is_some() && !state.shared.workflows.is_empty(),
        Action::CancelReopen => entry.is_some_and(|e| e.todo.is_some()),
        Action::Tick => entry
            .and_then(|e| e.todo.as_ref())
            .is_some_and(|t| t.state != TodoState::Cancelled && t.current_stage.is_some()),
        Action::OpenLink => state
            .tree
            .detail
            .as_ref()
            .is_some_and(|d| !links(d).1.is_empty()),
        Action::Expand => entry.is_some_and(|e| {
            !state.tree.expanded.contains(&e.id) && !index.children(&e.id).is_empty()
        }),
        Action::Collapse => entry.is_some_and(|e| {
            state.tree.expanded.contains(&e.id) || !index.ancestors(&e.id).is_empty()
        }),
        Action::ReorderUp | Action::ReorderDown => entry.is_some_and(|e| {
            let siblings = e.parent.map_or(index.roots(), |p| index.children(&p));
            siblings.iter().position(|id| *id == e.id).is_some_and(|i| {
                if action == Action::ReorderUp {
                    i > 0
                } else {
                    i + 1 < siblings.len()
                }
            })
        }),
        Action::Down
        | Action::Up
        | Action::First
        | Action::Last
        | Action::Open
        | Action::Edit
        | Action::ExternalEdit
        | Action::CopyLink
        | Action::Rename
        | Action::Delete
        | Action::Move => entry.is_some(),
        _ => false,
    }
}
