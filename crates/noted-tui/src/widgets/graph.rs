//! The bounded, left-to-right todo tracker.

use crate::{keymap::Action, theme::Theme};
use noted_core::{
    Todo, Workflow,
    graph::{Layout, Node, TrackerLinks},
};
use ratatui::text::{Line, Span};

/// The stage that `action` walks to in a layout, from stage `from`: along a layer with `Up` and
/// `Down`, to the nearest row of the previous or next layer with `Collapse` and `Expand`, to
/// either end with `First` and `Last`. Only stage nodes are visited; `None` where there is
/// nowhere to go.
pub(crate) fn walk(layout: &Layout, from: usize, action: Action) -> Option<usize> {
    use Action::*;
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

/// The stage that `action` moves to in the graph of a workflow. Past the bound of the graph
/// the keys follow the list.
pub(crate) fn graph_step(wf: &Workflow, from: usize, action: Action) -> Option<usize> {
    use Action::*;
    let count = wf.stages.len();
    let todo = Todo::new(None, wf.instantiate());
    let Some(layout) = noted_core::graph::layout(&todo.stages, false, 0) else {
        return match action {
            Up => from.checked_sub(1),
            Down => (from + 1 < count).then_some(from + 1),
            First => (from > 0).then_some(0),
            Last => (from + 1 < count).then_some(count - 1),
            _ => None,
        };
    };
    walk(&layout, from, action)
}

pub(crate) fn relation(role: &str, entry: &noted_core::index::Entry) -> String {
    format!("{role}: {} {}", entry.title, relation_progress(entry))
}

pub(crate) fn relation_progress(entry: &noted_core::index::Entry) -> String {
    let state = match noted_core::work_state(entry) {
        Some(noted_core::WorkState::NotStarted) => "not started",
        Some(noted_core::WorkState::InProgress) => "in progress",
        Some(noted_core::WorkState::Blocked) => "blocked",
        Some(noted_core::WorkState::Done) => "done",
        Some(noted_core::WorkState::Cancelled) => "cancelled",
        None => "",
    };
    format!("{state} {}/{}", entry.progress.done, entry.progress.total)
}
/// Draws stages and linked todos when the layout fits the available width.
pub fn draw_graph(
    todo: &Todo,
    links: &TrackerLinks<'_>,
    layout: &Layout,
    selected: Option<Node>,
    theme: &Theme,
    width: u16,
) -> Option<Vec<Line<'static>>> {
    draw_graph_in(todo, links, layout, selected, theme, width, false)
}

/// The width of the gap between two layers: three cells, four with the curved rule.
const fn gap_width(curved: bool) -> usize {
    if curved { 4 } else { 3 }
}

/// [`draw_graph`] with the choice of rule: the curved one (§10.3 "Connectors") leaves the
/// right of a node with a bar, turns in the second cell of the gap (`─╮`) and enters the
/// next node by a bar and the arrow (`╰─▶`); the v1.2 one has a gap of three cells.
pub(crate) fn draw_graph_in(
    todo: &Todo,
    links: &TrackerLinks<'_>,
    layout: &Layout,
    selected: Option<Node>,
    theme: &Theme,
    width: u16,
    curved: bool,
) -> Option<Vec<Line<'static>>> {
    draw_graph_with(todo, links, layout, selected, theme, width, curved, 16)
}

/// [`draw_graph_in`] with the width below which a stage name is no longer shortened; the
/// Workflows graph shares a narrow column with two panels and goes lower than the tracker.
#[allow(clippy::too_many_arguments)] // one more than draw_graph_in, which has seven
pub(crate) fn draw_graph_with(
    todo: &Todo,
    links: &TrackerLinks<'_>,
    layout: &Layout,
    selected: Option<Node>,
    theme: &Theme,
    width: u16,
    curved: bool,
    shortest: usize,
) -> Option<Vec<Line<'static>>> {
    let mut columns = Vec::new();
    for layer in &layout.layers {
        let mut column = Vec::new();
        for &node in layer {
            let label = match node {
                Node::Stage(i) => {
                    let s = todo.stages.get(i)?;
                    format!("{} {}", theme.stage(s.status), s.name)
                }
                Node::Child(i) => relation("Child", links.children.get(i)?),
                Node::Parent => relation("Parent", links.parent?),
                Node::MoreChildren(n) => format!("+{n} more children"),
                Node::Here => "This todo".into(),
                Node::Bend(_) => if theme.ascii { "-" } else { "─" }.into(),
            };
            column.push(if matches!(node, Node::Bend(_)) {
                Line::from(label)
            } else {
                theme.row(Some(node) == selected, Line::from(label))
            });
        }
        columns.push(column);
    }
    let mut widths: Vec<_> = columns
        .iter()
        .map(|c| c.iter().map(Line::width).max().unwrap_or(0))
        .collect();
    let required =
        widths.iter().sum::<usize>() + columns.len().saturating_sub(1) * gap_width(curved);
    // Only abbreviate stage names. Links keep their full destination and progress.
    let stage_columns: Vec<_> = layout
        .layers
        .iter()
        .map(|nodes| {
            nodes
                .iter()
                .all(|n| matches!(n, Node::Stage(_) | Node::Bend(_)))
        })
        .collect();
    for _ in usize::from(width)..required {
        let (_, widest) = widths
            .iter_mut()
            .enumerate()
            .filter(|(i, w)| stage_columns[*i] && **w > shortest)
            .max_by_key(|(_, w)| **w)?;
        *widest -= 1;
    }
    for (column, &room) in columns.iter_mut().zip(&widths) {
        for line in column.iter_mut().filter(|l| l.width() > room) {
            if let Some(label) = line.spans.last_mut() {
                label.content = theme
                    .truncate(&label.content, room.saturating_sub(2))
                    .into();
            }
        }
    }
    let height = columns.iter().map(Vec::len).max().unwrap_or(0);
    let mut gaps = vec![vec![[false; 4]; columns.len()]; height];
    let mut segment = |(layer, y): (usize, usize), (_, z): (usize, usize)| {
        gaps[y][layer][0] = true;
        gaps[z][layer][1] = true;
        for i in y.min(z)..y.max(z) {
            gaps[i][layer][3] = true;
            gaps[i + 1][layer][2] = true;
        }
    };
    for edge in layout.edges.iter().filter(|e| !e.broken) {
        let mut prev = layout.position(edge.from)?;
        for pos in edge.bends.iter().copied().chain(layout.position(edge.to)) {
            segment(prev, pos);
            prev = pos;
        }
    }
    let position = |node| {
        layout
            .layers
            .iter()
            .enumerate()
            .find_map(|(i, col)| Some((i, col.iter().position(|n| *n == node)?)))
    };
    for &(from, to) in &layout.link_edges {
        segment(position(from)?, position(to)?);
    }
    let mut lines = Vec::new();
    for (row, gap_row) in gaps.iter().enumerate() {
        let mut line = Line::default();
        for (i, column) in columns.iter().enumerate() {
            let cell = column.get(row).cloned().unwrap_or_default();
            let padding = widths[i] - cell.width();
            line.spans.extend(cell.spans);
            if i + 1 == columns.len() {
                break;
            }
            let bends = matches!(layout.layers[i].get(row), Some(Node::Bend(_)));
            line.push_span(
                if bends {
                    if theme.ascii { "-" } else { "─" }
                } else {
                    " "
                }
                .repeat(padding),
            );
            let [left, right, up, down] = gap_row[i];
            let bar = if theme.ascii { '-' } else { '─' };
            let joint = match (left, right, up, down) {
                (false, false, false, false) => ' ',
                (_, _, false, false) => bar,
                (false, false, _, _) => {
                    if theme.ascii {
                        '|'
                    } else {
                        '│'
                    }
                }
                _ if theme.ascii => '+',
                (false, true, true, false) => '╰',
                (true, false, true, false) => '╯',
                (false, true, false, true) => '╭',
                (true, false, false, true) => '╮',
                (_, _, false, true) => '┬',
                (_, _, true, false) => '┴',
                _ => '┼',
            };
            let into_bend = matches!(layout.layers[i + 1].get(row), Some(Node::Bend(_)));
            let end = if right && into_bend {
                bar
            } else if right {
                if theme.ascii { '>' } else { '▶' }
            } else {
                ' '
            };
            let cells = if curved {
                format!(
                    "{}{}{}{}",
                    if left { bar } else { ' ' },
                    joint,
                    if right { bar } else { ' ' },
                    end
                )
            } else {
                format!("{}{}{}", if left { bar } else { ' ' }, joint, end)
            };
            line.push_span(Span::styled(cells, theme.dim()));
        }
        lines.push(line);
    }
    Some(lines)
}
/// Describes the prerequisites of a stage.
pub fn needs_suffix(todo: &Todo, stage: usize, theme: &Theme) -> Option<Span<'static>> {
    let id = &todo.stages.get(stage)?.id;
    let needs = noted_core::graph::effective_needs(todo, id);
    if needs.is_empty() {
        return None;
    }
    let names = needs
        .iter()
        .filter_map(|id| {
            todo.stages
                .iter()
                .find(|s| &s.id == id)
                .map(|s| s.name.as_str())
        })
        .collect::<Vec<_>>();
    Some(Span::styled(
        format!(
            " {}{} {}",
            if todo.is_waiting(id) { "waiting " } else { "" },
            if theme.ascii { "<-" } else { "←" },
            names.join(", ")
        ),
        theme.dim(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use noted_core::workflow::StageDef;

    fn workflow(stages: &[(&str, &[&str])]) -> Workflow {
        Workflow {
            name: "test".into(),
            description: None,
            stages: stages
                .iter()
                .map(|(id, needs)| StageDef {
                    id: Some((*id).into()),
                    name: (*id).to_uppercase(),
                    needs: needs.iter().map(|n| (*n).into()).collect(),
                    description: None,
                })
                .collect(),
        }
    }

    #[test]
    fn a_diamond_is_walked_along_layers_and_across_them() {
        let wf = workflow(&[("a", &[]), ("b", &["a"]), ("c", &["a"]), ("d", &["b", "c"])]);
        let step = |from, action| graph_step(&wf, from, action);
        assert_eq!(step(0, Action::Expand), Some(1));
        assert_eq!(step(1, Action::Down), Some(2));
        assert_eq!(step(2, Action::Up), Some(1));
        assert_eq!(step(1, Action::Up), None);
        assert_eq!(step(2, Action::Down), None);
        assert_eq!(step(1, Action::Expand), Some(3));
        assert_eq!(step(3, Action::Collapse), Some(1));
        assert_eq!(step(0, Action::Collapse), None);
        assert_eq!(step(3, Action::Expand), None);
        assert_eq!(step(2, Action::First), Some(0));
        assert_eq!(step(0, Action::First), None);
        assert_eq!(step(0, Action::Last), Some(3));
        assert_eq!(step(3, Action::Last), None);
        assert_eq!(step(0, Action::Rename), None);
    }

    #[test]
    fn stages_without_edges_are_one_layer_and_walk_along_it() {
        let wf = workflow(&[("a", &[]), ("b", &[]), ("c", &[])]);
        let step = |from, action| graph_step(&wf, from, action);
        assert_eq!(step(0, Action::Down), Some(1));
        assert_eq!(step(0, Action::Up), None);
        assert_eq!(step(2, Action::Down), None);
        assert_eq!(step(1, Action::First), Some(0));
        assert_eq!(step(1, Action::Last), Some(2));
        assert_eq!(step(1, Action::Expand), None);
    }

    #[test]
    fn above_the_node_bound_there_is_no_layout_and_the_keys_follow_the_list() {
        let count = noted_core::limits::GRAPH_MAX_NODES + 1;
        let ids: Vec<String> = (0..count).map(|i| format!("s{i}")).collect();
        let stages: Vec<(&str, &[&str])> = ids.iter().map(|id| (id.as_str(), &[][..])).collect();
        let wf = workflow(&stages);
        let todo = Todo::new(None, wf.instantiate());
        assert!(noted_core::graph::layout(&todo.stages, false, 0).is_none());
        let step = |from, action| graph_step(&wf, from, action);
        assert_eq!(step(5, Action::Up), Some(4));
        assert_eq!(step(0, Action::Up), None);
        assert_eq!(step(5, Action::Down), Some(6));
        assert_eq!(step(count - 1, Action::Down), None);
        assert_eq!(step(5, Action::First), Some(0));
        assert_eq!(step(0, Action::First), None);
        assert_eq!(step(5, Action::Last), Some(count - 1));
        assert_eq!(step(count - 1, Action::Last), None);
        assert_eq!(step(5, Action::Expand), None);
        assert_eq!(step(5, Action::Collapse), None);
    }

    #[test]
    fn a_stage_that_is_not_in_the_layout_goes_nowhere() {
        let wf = workflow(&[("a", &[]), ("b", &["a"])]);
        assert_eq!(graph_step(&wf, 9, Action::Down), None);
    }
}
