// Stub of WP-101a: WP-115 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::theme::Theme;
use noted_core::{
    Todo,
    graph::{Layout, Node, TrackerLinks},
};
use ratatui::text::{Line, Span};
/// Draws stages and linked todos when the layout fits the available width.
pub fn draw_graph(
    todo: &Todo,
    links: &TrackerLinks<'_>,
    layout: &Layout,
    selected: Option<Node>,
    theme: &Theme,
    width: u16,
) -> Option<Vec<Line<'static>>> {
    todo!()
}
/// Describes the prerequisites of a stage.
pub fn needs_suffix(todo: &Todo, stage: usize, theme: &Theme) -> Option<Span<'static>> {
    todo!()
}
