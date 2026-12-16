// Stub of WP-101a: WP-111a implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::theme::Theme;
use ratatui::{Frame, layout::Rect, text::Line};
/// A titled view panel with optional counts and status.
pub struct Panel<'a> {
    pub name: &'a str,
    pub count: Option<String>,
    /// Optional style for the name only; the border and count keep their focus styles.
    pub title_style: Option<ratatui::style::Style>,
    pub focused: bool,
    pub bottom: Option<Line<'a>>,
}
impl Panel<'_> {
    /// Draws the panel and returns its inner area.
    pub fn draw(&self, theme: &Theme, frame: &mut Frame, area: Rect) -> Rect {
        todo!()
    }
}
/// Below this width, draw only the focused panel.
pub const NARROW: u16 = 60;
