// Stub of WP-101a: WP-116a implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{
    editor::{Editor, highlight::HighlightCache},
    theme::Theme,
};
use noted_highlight::Budget;
use ratatui::{
    Frame,
    layout::{Position, Rect},
};
use std::cell::RefCell;
/// Draws the editor and returns the visible cursor cell.
pub fn draw(
    editor: &Editor,
    cache: &RefCell<HighlightCache>,
    theme: &Theme,
    budget: &mut Budget,
    frame: &mut Frame,
    area: Rect,
) -> Option<Position> {
    todo!()
}
