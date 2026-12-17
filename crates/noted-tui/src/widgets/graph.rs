//! The bounded, left-to-right todo tracker.

use crate::theme::Theme;
use noted_core::{
    Todo,
    graph::{Layout, Node, TrackerLinks},
};
use ratatui::text::{Line, Span};

pub(crate) fn relation(role: &str, entry: &noted_core::index::Entry) -> String {
    let state = match noted_core::work_state(entry) {
        Some(noted_core::WorkState::NotStarted) => "not started",
        Some(noted_core::WorkState::InProgress) => "in progress",
        Some(noted_core::WorkState::Blocked) => "blocked",
        Some(noted_core::WorkState::Done) => "done",
        Some(noted_core::WorkState::Cancelled) => "cancelled",
        None => "",
    };
    format!(
        "{role}: {} {state} {}/{}",
        entry.title, entry.progress.done, entry.progress.total
    )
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
    let mut columns = Vec::new();
    for layer in &layout.layers {
        let mut column = Vec::new();
        for &node in layer {
            let label = match node {
                Node::Stage(i) => {
                    let s = todo.stages.get(i)?;
                    format!("{} {}", theme.stage(s.status), theme.truncate(&s.name, 18))
                }
                Node::Child(i) => relation("Child", links.children.get(i)?),
                Node::Parent => relation("Parent", links.parent?),
                Node::MoreChildren(n) => format!("+{n} more children"),
                Node::Here => "Here".into(),
                Node::Bend(_) => if theme.ascii { "-" } else { "─" }.into(),
            };
            column.push(theme.row(Some(node) == selected, Line::from(label)));
        }
        columns.push(column);
    }
    let widths: Vec<_> = columns
        .iter()
        .map(|c| c.iter().map(Line::width).max().unwrap_or(0))
        .collect();
    if widths.iter().sum::<usize>() + columns.len().saturating_sub(1) * 3 > usize::from(width) {
        return None;
    }
    let height = columns.iter().map(Vec::len).max().unwrap_or(0);
    let mut gaps = vec![vec![[false; 4]; height]; columns.len()];
    let mut segment = |(layer, y): (usize, usize), (_, z): (usize, usize)| {
        let cells = &mut gaps[layer];
        cells[y][0] = true;
        cells[z][1] = true;
        for i in y.min(z)..y.max(z) {
            cells[i][3] = true;
            cells[i + 1][2] = true;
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
    for row in 0..height {
        let mut line = Line::default();
        for (i, column) in columns.iter().enumerate() {
            let cell = column.get(row).cloned().unwrap_or_default();
            let padding = widths[i] - cell.width();
            line.spans.extend(cell.spans);
            if i + 1 == columns.len() {
                break;
            }
            line.push_span(" ".repeat(padding));
            let [left, right, up, down] = gaps[i][row];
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
            line.push_span(Span::styled(
                format!(
                    "{}{}{}",
                    if left { bar } else { ' ' },
                    joint,
                    if right {
                        if theme.ascii { '>' } else { '▶' }
                    } else {
                        ' '
                    }
                ),
                theme.dim(),
            ));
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
