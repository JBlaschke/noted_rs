//! Expandable item tree and preview (§9).

use crate::app::{Effect, ItemDetail, Message, Msg, ObservedIndex, OpRequest, State, ViewId};
use crate::keymap::{self, Action};
use crate::widgets::{
    progress,
    prompt::{Answer, Prompt},
};
use noted_core::ops::{DeleteMode, ItemPatch, NewItem, Placement};
use noted_core::{Expect, Index, ItemId, Kind, StageStatus, TodoState};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::Line,
    widgets::{Block, Borders, Paragraph, Wrap},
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
        Action::AddSibling | Action::AddChild | Action::AddTodo
    ) {
        let place = match (action, selected) {
            (Action::AddChild, _) => Placement::Last(selected),
            (_, Some(id)) => Placement::After(id),
            _ => Placement::Last(None),
        };
        let new = NewItem {
            place,
            ..Default::default()
        };
        if action == Action::AddTodo {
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
    let tree_area = if state.shared.size.0 >= 70 {
        let [tree, preview] =
            Layout::horizontal([Constraint::Percentage(58), Constraint::Fill(1)]).areas(area);
        let mut content = Vec::new();
        if let Some(detail) = &state.tree.detail {
            content.push(Line::from(detail.item.title.as_str()).bold());
            if let Some(todo) = &detail.item.todo {
                for stage in &todo.stages {
                    content.push(Line::from(format!(
                        "{} {}",
                        state.shared.theme.stage(stage.status),
                        stage.name
                    )));
                }
            }
            content.push(Line::default());
            content.extend(crate::widgets::markdown::render(
                &detail.item.body,
                &state.shared.index,
                &state.shared.theme,
                preview.width.saturating_sub(1),
            ));
        }
        let mut border = ratatui::symbols::border::PLAIN;
        if state.shared.theme.ascii {
            border.vertical_left = "|";
        }
        frame.render_widget(
            Paragraph::new(content).wrap(Wrap { trim: false }).block(
                Block::default()
                    .borders(Borders::LEFT)
                    .border_style(state.shared.theme.dim())
                    .border_set(border)
                    .title("Preview"),
            ),
            preview,
        );
        tree
    } else {
        area
    };
    let index = &state.shared.index;
    let theme = &state.shared.theme;
    let selected = selection(state);
    let mut lines = Vec::new();
    let mut cursor = 0;
    for (id, depth) in rows(index, &state.tree.expanded) {
        if index.lost().first() == Some(&id) {
            lines.push(Line::from("Lost and found").bold());
        }
        let Some(entry) = index.get(&id) else {
            continue;
        };
        let expanded = (!index.children(&id).is_empty()).then(|| state.tree.expanded.contains(&id));
        let fold = theme.fold(expanded);
        let kind = entry.todo.as_ref().map_or(theme.kind(entry.kind), |t| {
            theme.todo(t.state, t.active, t.blocked)
        });
        let indent = " ".repeat((depth * 2).min(usize::from(tree_area.width) / 3));
        let mut prefix = format!("{indent}{fold} {kind} ");
        let total = index.rollup(&id);
        let own = if entry.todo.is_some() {
            entry.progress
        } else {
            total
        };
        if !own.is_empty() {
            prefix.push_str(&format!(
                "{} {} ",
                progress::bar(own, progress::CELLS, theme),
                progress::label(own)
            ));
        }
        if entry.todo.is_some() && !total.is_empty() && total != own {
            prefix.push_str(&format!(
                "tree {} {} ",
                progress::bar(total, progress::CELLS, theme),
                progress::label(total)
            ));
        }
        let line = Line::from(prefix + &entry.title);
        if selected == Some(id) {
            cursor = lines.len();
        }
        lines.push(theme.row(selected == Some(id), line));
    }
    if lines.is_empty() {
        lines.push(Line::from("empty tree - a: add item"));
    }
    let skip = (cursor + 1).saturating_sub(usize::from(tree_area.height));
    frame.render_widget(
        Paragraph::new(lines.split_off(skip.min(lines.len()))),
        tree_area,
    );
}
