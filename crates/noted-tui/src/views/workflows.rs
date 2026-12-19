//! Workflow templates and their versioned stage edits.
use std::collections::BTreeMap;

use noted_core::{
    Expect, Hash, Todo, Workflow,
    graph::{self, Layout as GraphLayout, Node, Refusal, TrackerLinks},
    ops::{StageKey, WorkflowEdit},
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::{
    Effect, Msg, State, ViewId,
    app::{Message, OpRequest, SizeClass, TextTarget},
    keymap::{self, Action},
    widgets::{
        graph::draw_graph_with,
        markdown,
        panel::{NARROW, Panel},
        prompt::{Answer, Prompt, PromptKind},
    },
};

const VIEW: ViewId = ViewId::Workflows;

/// The widths of the first two columns of the wide layout (§9 "Workflows (v1.3)").
const TEMPLATES_WIDTH: u16 = 28;
const STAGES_WIDTH: u16 = 40;
const STAGES_WIDTH_EXTRA: u16 = 50;

/// The panel that has the focus. The compact layout has the first two only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pane {
    #[default]
    Workflows,
    Stages,
    Graph,
    Options,
}

const PANES: [Pane; 4] = [Pane::Workflows, Pane::Stages, Pane::Graph, Pane::Options];

#[derive(Clone, Debug)]
struct Draft {
    slug: String,
    hash: Hash,
    stage: StageKey,
    candidates: Vec<StageKey>,
    prompt: Prompt,
}

/// Template and stage selection, loaded revision and outstanding edits.
#[derive(Clone, Debug, Default)]
pub struct WorkflowsState {
    slug: Option<String>,
    stage: usize,
    stage_id: Option<String>,
    pane: Pane,
    // The row of Options' checklist, among the other stages.
    option: usize,
    // The editor can take the text from the same revision as OpenText.
    pub(crate) loaded: Option<(Workflow, Hash)>,
    notice: Option<String>,
    // A second demand for a slug supersedes its in-flight read. Its answer
    // starts the replacement read instead of installing the old revision.
    loading: BTreeMap<String, bool>,
    pending: Option<Draft>,
    submitted: Vec<(OpRequest, Option<Draft>)>,
    refused: Vec<Draft>,
}

impl WorkflowsState {
    fn load(&mut self) -> Vec<Effect> {
        if let Some((workflow, _)) = self.loaded.take() {
            self.stage_id = workflow.stages.get(self.stage).and_then(|s| s.id.clone());
        }
        self.notice = None;
        let Some(slug) = &self.slug else {
            return vec![];
        };
        if let Some(again) = self.loading.get_mut(slug) {
            *again = true;
            vec![]
        } else {
            self.loading.insert(slug.clone(), false);
            vec![Effect::LoadWorkflow(slug.clone())]
        }
    }

    fn select(&mut self, slug: Option<String>) -> Vec<Effect> {
        if self.slug != slug {
            self.loaded = None;
            self.stage_id = None;
            self.slug = slug;
            self.stage = 0;
            self.pane = Pane::Workflows;
            self.option = 0;
        }
        self.load()
    }

    fn send(
        &mut self,
        slug: String,
        hash: Hash,
        edit: WorkflowEdit,
        draft: Option<Draft>,
    ) -> Vec<Effect> {
        let request = OpRequest::EditWorkflow {
            slug,
            edit,
            expect: Expect::Hash(hash),
        };
        self.submitted.push((request.clone(), draft));
        vec![Effect::Op {
            owner: VIEW,
            request: Box::new(request),
        }]
    }
}

fn template_row(state: &State) -> usize {
    state
        .shared
        .workflows
        .iter()
        .position(|(slug, _)| Some(slug) == state.workflows.slug.as_ref())
        .unwrap_or(0)
}

fn is_wide(state: &State) -> bool {
    state.shared.class() != SizeClass::Compact
}

/// The focused panel as drawn: Graph and Options exist in the wide layout only.
fn pane_of(state: &State) -> Pane {
    match state.workflows.pane {
        Pane::Graph | Pane::Options if !is_wide(state) => Pane::Stages,
        pane => pane,
    }
}

/// The stages that Options lists: every stage but the selected one.
fn others(wf: &Workflow, selected: usize) -> Vec<usize> {
    (0..wf.stages.len()).filter(|&j| j != selected).collect()
}

/// The template as a todo, stage for stage, and its layout; `None` over the bound of the graph.
fn drawn(wf: &Workflow) -> Option<(Todo, GraphLayout)> {
    let todo = Todo::new(None, wf.instantiate());
    let layout = graph::layout(&todo.stages, false, 0)?;
    Some((todo, layout))
}

/// The stage that `action` moves to in Graph: along a layer with `Up` and `Down`, to the
/// nearest row of the next layer with `Collapse` and `Expand`, to either end with `First` and
/// `Last`. Past the bound of the graph the keys follow the list.
fn graph_step(wf: &Workflow, from: usize, action: Action) -> Option<usize> {
    use Action::*;
    let count = wf.stages.len();
    let Some((_, layout)) = drawn(wf) else {
        return match action {
            Up => from.checked_sub(1),
            Down => (from + 1 < count).then_some(from + 1),
            First => (from > 0).then_some(0),
            Last => (from + 1 < count).then_some(count - 1),
            _ => None,
        };
    };
    let stages = |layer: usize| -> Vec<(usize, usize)> {
        layout.layers[layer]
            .iter()
            .enumerate()
            .filter_map(|(row, node)| match node {
                Node::Stage(i) => Some((row, *i)),
                _ => None,
            })
            .collect()
    };
    let (layer, row) = layout.position(from)?;
    let all: Vec<usize> = (0..layout.layers.len())
        .flat_map(|l| stages(l).into_iter().map(|(_, i)| i))
        .collect();
    match action {
        Up | Down => {
            let column = stages(layer);
            let at = column.iter().position(|&(_, i)| i == from)?;
            let to = if action == Up {
                at.checked_sub(1)?
            } else {
                at + 1
            };
            column.get(to).map(|&(_, i)| i)
        }
        Collapse | Expand => {
            let layers: Vec<usize> = if action == Collapse {
                (0..layer).rev().collect()
            } else {
                (layer + 1..layout.layers.len()).collect()
            };
            layers.into_iter().find_map(|l| {
                stages(l)
                    .into_iter()
                    .min_by_key(|&(r, _)| r.abs_diff(row))
                    .map(|(_, i)| i)
            })
        }
        First => all.first().copied().filter(|&i| i != from),
        Last => all.last().copied().filter(|&i| i != from),
        _ => None,
    }
}

/// Whether the current panel can execute this action.
pub fn offers(state: &State, action: Action) -> bool {
    use Action::*;
    let w = &state.workflows;
    let pane = pane_of(state);
    let focused = pane != Pane::Workflows;
    let wf = w.loaded.as_ref().map(|(wf, _)| wf);
    let stages = wf.map_or(0, |wf| wf.stages.len());
    let others = stages.saturating_sub(1);
    let (row, count) = if focused {
        (w.stage, stages)
    } else {
        (template_row(state), state.shared.workflows.len())
    };
    match action {
        First | Last | Up | Down if pane == Pane::Graph => {
            wf.is_some_and(|wf| graph_step(wf, w.stage, action).is_some())
        }
        Collapse | Expand => {
            pane == Pane::Graph && wf.is_some_and(|wf| graph_step(wf, w.stage, action).is_some())
        }
        First | Up if pane == Pane::Options => w.option.min(others.saturating_sub(1)) > 0,
        Last | Down if pane == Pane::Options => w.option.saturating_add(1) < others,
        Tick => pane == Pane::Options && others > 0,
        First | Up => row > 0 && count > 0,
        Last | Down => row + 1 < count,
        NextTab | PrevTab => focused || stages > 0,
        Open => matches!(pane, Pane::Workflows | Pane::Graph) && stages > 0,
        AddStage | Rename | Edit | EditNeeds => focused && row < stages,
        Delete => focused && stages > 1,
        ReorderDown => focused && row + 1 < stages,
        ReorderUp => focused && row > 0 && row < stages,
        _ => false,
    }
}

fn stage_key(wf: &Workflow, i: usize) -> StageKey {
    wf.stages[i]
        .id
        .clone()
        .map_or(StageKey::Row(i), StageKey::Id)
}

fn key(state: &mut State, action: Action) -> Vec<Effect> {
    use Action::*;
    let list_row = template_row(state);
    let wide = is_wide(state);
    let pane = pane_of(state);
    if matches!(action, Open | NextTab | PrevTab) {
        state.workflows.pane = match (wide, action) {
            (false, _) if pane == Pane::Workflows => Pane::Stages,
            (false, _) => Pane::Workflows,
            (true, Open) if pane == Pane::Graph => Pane::Options,
            (true, Open) => Pane::Stages,
            (true, _) => {
                let at = PANES.iter().position(|&p| p == pane).unwrap_or(0);
                let to = if action == NextTab {
                    at + 1
                } else {
                    at + PANES.len() - 1
                };
                PANES[to % PANES.len()]
            }
        };
        return vec![];
    }
    if action == Tick {
        return tick(state);
    }
    let w = &mut state.workflows;
    if matches!(action, Up | Down | First | Last | Collapse | Expand) {
        let stages = w.loaded.as_ref().map_or(0, |(wf, _)| wf.stages.len());
        let (row, count) = match pane {
            Pane::Workflows => (list_row, state.shared.workflows.len()),
            Pane::Options => (w.option, stages.saturating_sub(1)),
            _ => (w.stage, stages),
        };
        let next = match action {
            Up => row.saturating_sub(1),
            Down => (row + 1).min(count.saturating_sub(1)),
            First => 0,
            _ => count.saturating_sub(1),
        };
        match pane {
            Pane::Workflows => {
                return w.select(
                    state
                        .shared
                        .workflows
                        .get(next)
                        .map(|(slug, _)| slug.clone()),
                );
            }
            Pane::Stages => {
                w.stage = next;
                w.option = 0;
            }
            Pane::Graph => {
                if let Some(to) = w
                    .loaded
                    .as_ref()
                    .and_then(|(wf, _)| graph_step(wf, w.stage, action))
                {
                    w.stage = to;
                    w.option = 0;
                }
            }
            Pane::Options => w.option = next,
        }
        return vec![];
    }
    let (Some(slug), Some((wf, hash))) = (w.slug.clone(), &w.loaded) else {
        return vec![];
    };
    let hash = *hash;
    let i = w.stage;
    let stage = stage_key(wf, i);
    let def = &wf.stages[i];
    let mut candidates = vec![];
    let prompt = match action {
        AddStage => Prompt::line(VIEW, "add", "new stage name", ""),
        Rename => Prompt::line(VIEW, "rename", "rename stage", &def.name),
        Delete => Prompt::confirm(VIEW, "remove", &format!("remove {}. {}?", i + 1, def.name)),
        EditNeeds => {
            let mut names = vec![];
            let mut picked = vec![];
            for (j, other) in wf.stages.iter().enumerate().filter(|(j, _)| *j != i) {
                names.push(format!("{}. {}", j + 1, other.name));
                candidates.push(stage_key(wf, j));
                picked.push(other.id.as_ref().is_some_and(|id| def.needs.contains(id)));
            }
            Prompt::pick(VIEW, "needs", "stage needs", names, picked)
        }
        ReorderUp | ReorderDown => {
            let to = if action == ReorderUp { i - 1 } else { i + 1 };
            return w.send(slug, hash, WorkflowEdit::Move { stage, to }, None);
        }
        Edit => {
            return vec![Effect::Msg(Box::new(Msg::OpenText {
                target: Box::new(TextTarget::StageDescription { slug, stage }),
                hash,
            }))];
        }
        _ => return vec![],
    };
    w.pending = Some(Draft {
        slug,
        hash,
        stage,
        candidates,
        prompt: prompt.clone(),
    });
    state.prompt = Some(prompt);
    vec![]
}

/// Ticks or unticks the prerequisite under the cursor of Options: one `SetNeeds` that carries
/// the hash of the file as it was drawn. A tick that closes a cycle is refused here.
fn tick(state: &mut State) -> Vec<Effect> {
    let w = &mut state.workflows;
    let (Some(slug), Some((wf, hash))) = (w.slug.clone(), &w.loaded) else {
        return vec![];
    };
    let hash = *hash;
    let i = w.stage;
    let others = others(wf, i);
    let Some(&target) = others.get(w.option.min(others.len().saturating_sub(1))) else {
        return vec![];
    };
    let ticked = |j: usize| {
        wf.stages[j]
            .id
            .as_ref()
            .is_some_and(|id| wf.stages[i].needs.contains(id))
    };
    let needs: Vec<usize> = others
        .iter()
        .copied()
        .filter(|&j| ticked(j) != (j == target))
        .collect();
    if !ticked(target)
        && let Some(cycle) = closes_cycle(wf, i, &needs)
    {
        let arrow = if state.shared.theme.ascii {
            "->"
        } else {
            "→"
        };
        state.shared.message = Some(Message::error(format!(
            "{} needs {}: that closes a cycle ({}), nothing written",
            wf.stages[i].name,
            wf.stages[target].name,
            cycle.join(&format!(" {arrow} "))
        )));
        return vec![];
    }
    let edit = WorkflowEdit::SetNeeds {
        stage: stage_key(wf, i),
        needs: needs.iter().map(|&j| stage_key(wf, j)).collect(),
    };
    w.send(slug, hash, edit, None)
}

/// The names of the stages of the cycle that stage `i` needing `needs` would close.
fn closes_cycle(wf: &Workflow, i: usize, needs: &[usize]) -> Option<Vec<String>> {
    let old = Todo::new(None, wf.instantiate());
    let mut new = old.clone();
    new.stages[i].needs = needs.iter().map(|&j| old.stages[j].id.clone()).collect();
    let Err(Refusal::Cycle { stages }) = graph::check_change(Some(&old), &new) else {
        return None;
    };
    Some(
        stages
            .iter()
            .filter_map(|id| old.stages.iter().position(|s| &s.id == id))
            .map(|k| wf.stages[k].name.clone())
            .collect(),
    )
}

fn submit(w: &mut WorkflowsState, tag: &str, answer: &Answer) -> Vec<Effect> {
    if w.pending.as_ref().is_none_or(|d| d.prompt.tag != tag) {
        return vec![];
    }
    let Some(mut d) = w.pending.take() else {
        return vec![];
    };
    let stage = d.stage.clone();
    let edit = match (tag, answer) {
        ("rename" | "add", Answer::Text(name)) => {
            d.prompt = Prompt::line(VIEW, d.prompt.tag, &d.prompt.title, name);
            if tag == "add" {
                WorkflowEdit::Add {
                    name: name.clone(),
                    after: Some(stage),
                }
            } else {
                WorkflowEdit::Rename {
                    stage,
                    name: name.clone(),
                }
            }
        }
        ("needs", Answer::Picked(rows)) => {
            let Some(needs) = rows.iter().map(|&i| d.candidates.get(i).cloned()).collect() else {
                return vec![];
            };
            if let PromptKind::Pick { picked, .. } = &mut d.prompt.kind {
                picked.fill(false);
                for &i in rows {
                    picked[i] = true;
                }
            }
            WorkflowEdit::SetNeeds { stage, needs }
        }
        ("remove", Answer::Yes) => WorkflowEdit::Remove { stage },
        _ => return vec![],
    };
    w.send(d.slug.clone(), d.hash, edit, Some(d))
}

/// Handles navigation, versioned prompt answers and worker replies.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    let active = state.view == VIEW;
    let w = &mut state.workflows;
    let effects = match msg {
        Msg::Go(VIEW) | Msg::Back | Msg::Reloaded(_) if active => {
            let slug = w
                .slug
                .clone()
                .filter(|s| state.shared.workflows.iter().any(|(slug, _)| slug == s))
                .or_else(|| state.shared.workflows.first().map(|(s, _)| s.clone()));
            Some(w.select(slug))
        }
        Msg::WorkflowLoaded(reply) => {
            let again = w.loading.remove(&reply.slug)?;
            if w.slug.as_ref() != Some(&reply.slug) {
                return None;
            }
            if again {
                Some(w.load())
            } else {
                match &reply.result {
                    Ok(Some((wf, hash))) => {
                        w.stage = w
                            .stage_id
                            .as_ref()
                            .and_then(|id| wf.stages.iter().position(|s| s.id.as_ref() == Some(id)))
                            .unwrap_or_else(|| w.stage.min(wf.stages.len().saturating_sub(1)));
                        w.loaded = Some((wf.clone(), *hash));
                    }
                    other => {
                        let message = other
                            .as_ref()
                            .err()
                            .cloned()
                            .unwrap_or_else(|| format!("template {} is gone", reply.slug));
                        w.notice = Some(message.clone());
                        if active {
                            state.shared.message = Some(Message::error(message));
                        }
                    }
                }
                None
            }
        }
        Msg::Key(k) if active => {
            let action = keymap::action(VIEW, *k)?;
            if !offers(state, action) {
                return None;
            }
            Some(key(state, action))
        }
        Msg::PromptDone {
            owner: VIEW,
            tag,
            answer,
        } => Some(submit(w, tag, answer)),
        Msg::OpDone(done) if done.owner == VIEW => {
            let i = w
                .submitted
                .iter()
                .position(|(req, _)| req == &done.request)?;
            let (OpRequest::EditWorkflow { slug, .. }, draft) = w.submitted.remove(i) else {
                return None;
            };
            if done.result.is_err()
                && let Some(mut d) = draft
            {
                if !d.prompt.title.ends_with("(draft retained)") {
                    d.prompt.title = format!("{} — {slug} (draft retained)", d.prompt.title);
                }
                w.refused.push(d);
            }
            (w.slug.as_ref() == Some(&slug)).then(|| w.load())
        }
        _ => None,
    };
    let w = &mut state.workflows;
    if active
        // The event loop need not redraw for a tick alone.
        && !matches!(msg, Msg::Tick(_))
        && state.prompt.is_none()
        && let Some(i) = w.refused.iter().position(|d| {
            Some(&d.slug) == w.slug.as_ref()
                || !state.shared.workflows.iter().any(|(s, _)| s == &d.slug)
        })
    {
        let draft = w.refused.remove(i);
        state.prompt = Some(draft.prompt.clone());
        w.pending = Some(draft);
    }
    effects
}

/// Draws the template list and the selected template's stage definitions.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    if is_wide(state) {
        return draw_wide(state, frame, area);
    }
    let w = &state.workflows;
    let theme = &state.shared.theme;
    let focused = pane_of(state) != Pane::Workflows;
    let narrow = area.width < NARROW;
    let [left, right] = if narrow {
        [area, area]
    } else {
        Layout::horizontal([
            Constraint::Length((area.width / 2).min(46)),
            Constraint::Fill(1),
        ])
        .areas(area)
    };
    if !narrow || !focused {
        draw_templates(state, frame, left, !focused);
    }
    if narrow && !focused {
        return;
    }
    let title = w
        .loaded
        .as_ref()
        .map(|(wf, _)| wf.name.as_str())
        .unwrap_or("Stages");
    let inner = Panel::new(title, None, focused).draw(theme, frame, right);
    draw_stages(state, frame, inner, focused, false);
}

fn draw_templates(state: &State, frame: &mut Frame, area: Rect, focused: bool) {
    let w = &state.workflows;
    let theme = &state.shared.theme;
    let row = template_row(state);
    let list = &state.shared.workflows;
    let inner =
        Panel::new("Workflows", Some(list.len().to_string()), focused).draw(theme, frame, area);
    let first = (row + 1).saturating_sub(usize::from(inner.height));
    let rows = list
        .iter()
        .enumerate()
        .skip(first)
        .take(inner.height.into())
        .map(|(i, (slug, wf))| {
            let wf = w
                .loaded
                .as_ref()
                .filter(|_| w.slug.as_ref() == Some(slug))
                .map_or(wf, |(loaded, _)| loaded);
            let mut line = Line::from(wf.name.as_str());
            line.push_span(Span::styled(
                format!("  {slug}  ({})", wf.stages.len()),
                theme.dim(),
            ));
            theme.row(i == row, line)
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(rows), inner);
}

/// What the panels say while no template is loaded.
fn draw_unloaded(state: &State, frame: &mut Frame, inner: Rect) {
    let w = &state.workflows;
    state.shared.theme.empty(
        frame,
        inner,
        w.notice.as_deref().unwrap_or(if w.slug.is_some() {
            "loading template"
        } else {
            "no templates"
        }),
    );
}

/// The stage rows; the wide layout leaves the description to its preview.
fn draw_stages(state: &State, frame: &mut Frame, inner: Rect, focused: bool, wide: bool) {
    let w = &state.workflows;
    let theme = &state.shared.theme;
    let Some((wf, _)) = &w.loaded else {
        draw_unloaded(state, frame, inner);
        return;
    };
    let mut lines = vec![];
    let mut first = 0;
    for (i, stage) in wf.stages.iter().enumerate() {
        let heading = lines.len();
        let mut line = Line::from(format!("{}. {}", i + 1, stage.name));
        if !stage.needs.is_empty() {
            let needs = stage
                .needs
                .iter()
                .map(|id| {
                    wf.stages
                        .iter()
                        .find(|s| s.id.as_ref() == Some(id))
                        .map_or(id.as_str(), |s| s.name.as_str())
                })
                .collect::<Vec<_>>()
                .join(", ");
            let arrow = if theme.ascii { "<-" } else { "←" };
            line.push_span(Span::styled(format!(" {arrow} {needs}"), theme.dim()));
        }
        lines.extend(crate::theme::wrap_indented(
            &theme.row(focused && i == w.stage, line),
            inner.width,
            4,
        ));
        if !wide && let Some(text) = stage.description.as_ref().and_then(|s| s.lines().next()) {
            lines.extend(crate::theme::wrap_indented(
                &theme.detail(Span::styled(text, theme.dim())),
                inner.width,
                4,
            ));
        }
        if i == w.stage {
            first = lines
                .len()
                .saturating_sub(usize::from(inner.height))
                .min(heading);
        }
    }
    frame.render_widget(Paragraph::new(lines.split_off(first)), inner);
}

/// The wide layout: Workflows, Stages, and Graph, Options and Description in the third column.
fn draw_wide(state: &State, frame: &mut Frame, area: Rect) {
    let w = &state.workflows;
    let theme = &state.shared.theme;
    let pane = pane_of(state);
    let stages_width = if state.shared.class() == SizeClass::Extra {
        STAGES_WIDTH_EXTRA
    } else {
        STAGES_WIDTH
    };
    let [templates, stages, right] = Layout::horizontal([
        Constraint::Length(TEMPLATES_WIDTH),
        Constraint::Length(stages_width),
        Constraint::Fill(1),
    ])
    .areas(area);
    draw_templates(state, frame, templates, pane == Pane::Workflows);
    let count = w.loaded.as_ref().map(|(wf, _)| wf.stages.len().to_string());
    let inner = Panel::new("Stages", count, pane == Pane::Stages).draw(theme, frame, stages);
    draw_stages(state, frame, inner, pane != Pane::Workflows, true);

    let others = w
        .loaded
        .as_ref()
        .map_or(0, |(wf, _)| wf.stages.len().saturating_sub(1));
    let wanted_graph = graph_lines(state, right.width.saturating_sub(2)).map_or(0, |(lines, _)| {
        u16::try_from(lines.len() + 2).unwrap_or(u16::MAX)
    });
    let graph_height = wanted_graph
        .min(area.height * 40 / 100)
        .max(6)
        .min(area.height.saturating_sub(8));
    let rest = area.height - graph_height;
    let wanted = u16::try_from(4 + others).unwrap_or(u16::MAX);
    let options_height = wanted.min(rest * 3 / 5).max(rest.min(5));
    let [graph, options, description] = Layout::vertical([
        Constraint::Length(graph_height),
        Constraint::Length(options_height),
        Constraint::Fill(1),
    ])
    .areas(right);
    let inner = Panel::new("Graph", None, pane == Pane::Graph).draw(theme, frame, graph);
    draw_graph(state, frame, inner);
    let inner = Panel::new("Options", None, pane == Pane::Options).draw(theme, frame, options);
    draw_options(state, frame, inner, pane == Pane::Options);
    let inner = Panel::new("Description", None, false).draw(theme, frame, description);
    draw_description(state, frame, inner);
}

/// The graph's lines and the row of the selected stage, when the template can be laid out.
fn graph_lines(state: &State, width: u16) -> Option<(Vec<Line<'static>>, usize)> {
    let w = &state.workflows;
    let (wf, _) = w.loaded.as_ref()?;
    let (todo, layout) = drawn(wf)?;
    let links = TrackerLinks {
        parent: None,
        children: vec![],
        child_count: 0,
    };
    let lines = draw_graph_with(
        &todo,
        &links,
        &layout,
        Some(Node::Stage(w.stage)),
        &state.shared.theme,
        width,
        true,
        8,
    )?;
    let row = layout.position(w.stage).map_or(0, |(_, row)| row);
    Some((lines, row))
}

fn draw_graph(state: &State, frame: &mut Frame, inner: Rect) {
    let w = &state.workflows;
    let theme = &state.shared.theme;
    let Some((wf, _)) = &w.loaded else {
        draw_unloaded(state, frame, inner);
        return;
    };
    let (lines, row) = graph_lines(state, inner.width).unwrap_or_else(|| {
        let lines = wf
            .stages
            .iter()
            .enumerate()
            .map(|(i, stage)| {
                let label = format!(
                    "{} {}",
                    theme.stage(noted_core::StageStatus::NotStarted),
                    stage.name
                );
                theme.row(i == w.stage, Line::from(label))
            })
            .collect();
        (lines, w.stage)
    });
    let first = (row + 1).saturating_sub(usize::from(inner.height));
    frame.render_widget(
        Paragraph::new(lines.into_iter().skip(first).collect::<Vec<_>>()),
        inner,
    );
}

fn draw_options(state: &State, frame: &mut Frame, inner: Rect, focused: bool) {
    let w = &state.workflows;
    let theme = &state.shared.theme;
    let Some((wf, _)) = &w.loaded else {
        draw_unloaded(state, frame, inner);
        return;
    };
    let Some(def) = wf.stages.get(w.stage) else {
        return;
    };
    let others = others(wf, w.stage);
    let cursor = w.option.min(others.len().saturating_sub(1));
    let mut lines = vec![
        Line::from(vec![
            Span::styled("Name   ", theme.dim()),
            Span::raw(def.name.clone()),
        ]),
        theme.heading("Needs", None, false),
    ];
    if others.is_empty() {
        lines.push(Line::styled("No other stage", theme.dim()));
    }
    let room = usize::from(inner.height).saturating_sub(2);
    let first = (cursor + 1).saturating_sub(room);
    for (k, &j) in others.iter().enumerate().skip(first).take(room) {
        let ticked = wf.stages[j]
            .id
            .as_ref()
            .is_some_and(|id| def.needs.contains(id));
        let line = Line::from(format!(
            "[{}] {}. {}",
            if ticked { "x" } else { " " },
            j + 1,
            wf.stages[j].name
        ));
        lines.push(theme.row(focused && k == cursor, line));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_description(state: &State, frame: &mut Frame, inner: Rect) {
    let w = &state.workflows;
    let theme = &state.shared.theme;
    let Some((wf, _)) = &w.loaded else {
        draw_unloaded(state, frame, inner);
        return;
    };
    let text = wf
        .stages
        .get(w.stage)
        .and_then(|s| s.description.as_deref())
        .filter(|d| !d.trim().is_empty());
    let lines = match text {
        Some(text) => markdown::render(
            text,
            &state.shared.index,
            theme,
            inner.width,
            &mut state.shared.budget(),
        ),
        None => vec![Line::styled("No description", theme.dim())],
    };
    let lines: Vec<_> = lines.into_iter().take(usize::from(inner.height)).collect();
    frame.render_widget(Paragraph::new(lines), inner);
}
