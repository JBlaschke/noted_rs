//! The terminal UI of `noted` (`docs/DESIGN.md` §5.6 and §9).
//!
//! The state changes only in the pure [`update`]; everything that touches the store, the
//! terminal or the network is an [`Effect`] that the event loop carries out.

#![forbid(unsafe_code)]

pub mod app;
pub mod keymap;
pub mod term;
pub mod theme;
pub mod worker;

/// The views of §9. Each module owns its part of the [`State`], a `handle` and a `draw`.
pub mod views {
    pub mod help;
    pub mod item;
    pub mod search;
    pub mod sync;
    pub mod todos;
    pub mod tree;
}

/// Widgets that several views use.
pub mod widgets {
    pub(crate) mod archive;
    pub mod progress;
    pub mod prompt;

    use ratatui::{
        style::Style,
        text::{Line, Span},
    };
    use unicode_width::UnicodeWidthStr;

    pub(crate) fn wrap(line: &Line<'_>, width: u16) -> Vec<Line<'static>> {
        let mut out = Vec::new();
        let mut row = Line::default();
        let mut cells = 0;
        for g in line.styled_graphemes(Style::default()) {
            let w = g.symbol.width();
            if cells > 0 && cells + w > usize::from(width) {
                out.push(std::mem::take(&mut row));
                cells = 0;
            }
            if let Some(last) = row.spans.last_mut()
                && last.style == g.style
            {
                last.content.to_mut().push_str(g.symbol);
            } else {
                row.spans.push(Span::styled(g.symbol.to_owned(), g.style));
            }
            cells += w;
        }
        out.push(row);
        out
    }
}

pub use app::{Effect, Msg, State, TuiOptions, ViewId, run, update, view};
