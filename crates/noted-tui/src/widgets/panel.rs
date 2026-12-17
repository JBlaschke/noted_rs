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
impl<'a> Panel<'a> {
    pub(crate) fn new(name: &'a str, count: Option<String>, focused: bool) -> Self {
        Self {
            name,
            count,
            focused,
            title_style: None,
            bottom: None,
        }
    }
    fn block(area: Rect) -> ratatui::widgets::Block<'a> {
        ratatui::widgets::Block::bordered().padding(ratatui::widgets::Padding::horizontal(
            u16::from(area.width >= 16),
        ))
    }

    pub(crate) fn inner(area: Rect) -> Rect {
        Self::block(area).inner(area)
    }

    /// Draws the panel and returns its inner area.
    pub fn draw(&self, theme: &Theme, frame: &mut Frame, area: Rect) -> Rect {
        use ratatui::style::{Color, Modifier};
        use ratatui::text::Span;
        let border = theme.border(self.focused);
        let mut name = border
            .patch(self.title_style.unwrap_or_default())
            .add_modifier(Modifier::BOLD);
        if theme.no_color {
            name.fg = None;
        }
        let mut title = Line::from(vec![Span::raw(" "), Span::styled(self.name, name)]);
        if let Some(count) = &self.count {
            title.push_span(Span::styled(
                format!(" {count}"),
                theme.dim().fg(Color::Reset),
            ));
        }
        title.push_span(" ");
        let mut block = Self::block(area)
            .border_set(theme.border_set())
            .border_style(border)
            .title(title);
        if let Some(bottom) = &self.bottom {
            block = block.title_bottom(bottom.clone());
        }
        let inner = block.inner(area);
        frame.render_widget(block, area);
        inner
    }
}
/// Below this width, draw only the focused panel.
pub const NARROW: u16 = 60;
