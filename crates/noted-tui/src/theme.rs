//! Glyphs and styles, in the Unicode and the ASCII form (§9).

use noted_core::{Kind, StageStatus, TodoState};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

/// Split a styled line at terminal-cell boundaries without breaking graphemes.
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

/// How to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Theme {
    /// Use ASCII characters only (`ui.ascii`, `--ascii`).
    pub ascii: bool,
}

impl Theme {
    /// The glyph of a stage status: `○ ◐ ⊘ ● ⊖`, in ASCII `[ ] [~] [!] [x] [-]`.
    pub fn stage(&self, status: StageStatus) -> &'static str {
        let (unicode, ascii) = match status {
            StageStatus::NotStarted => ("○", "[ ]"),
            StageStatus::InProgress => ("◐", "[~]"),
            StageStatus::Blocked => ("⊘", "[!]"),
            StageStatus::Done => ("●", "[x]"),
            StageStatus::Skipped => ("⊖", "[-]"),
        };
        if self.ascii { ascii } else { unicode }
    }

    /// The glyph of a todo row: that of its first open stage, or of its state when it is done
    /// or cancelled.
    pub fn todo(&self, state: TodoState, active: bool, blocked: bool) -> &'static str {
        self.stage(match state {
            TodoState::Done => StageStatus::Done,
            TodoState::Cancelled => StageStatus::Skipped,
            TodoState::Open if blocked => StageStatus::Blocked,
            TodoState::Open if active => StageStatus::InProgress,
            TodoState::Open => StageStatus::NotStarted,
        })
    }

    /// The glyph of an item kind in the tree.
    pub fn kind(&self, kind: Kind) -> &'static str {
        match kind {
            Kind::Note if self.ascii => "*",
            Kind::Note => "•",
            Kind::Todo => self.stage(StageStatus::NotStarted),
        }
    }

    /// The glyphs of a tree row that is collapsed, expanded or has no children.
    pub fn fold(&self, expanded: Option<bool>) -> &'static str {
        match expanded {
            None => " ",
            Some(true) if self.ascii => "v",
            Some(false) if self.ascii => ">",
            Some(true) => "▾",
            Some(false) => "▸",
        }
    }

    /// The filled and the empty cell of a progress bar: `▰` and `▱`, in ASCII `#` and `.`.
    pub fn bar_cells(&self) -> (&'static str, &'static str) {
        if self.ascii {
            ("#", ".")
        } else {
            ("▰", "▱")
        }
    }

    /// The character that ends a text that was cut: `…`, in ASCII `~`.
    pub fn ellipsis(&self) -> &'static str {
        if self.ascii { "~" } else { "…" }
    }

    /// The style of the selected row.
    pub fn selected(&self) -> Style {
        Style::default().add_modifier(Modifier::REVERSED)
    }

    /// The style of secondary text (ids, dates, hints).
    pub fn dim(&self) -> Style {
        Style::default().add_modifier(Modifier::DIM)
    }

    /// The style of an error message.
    pub fn error(&self) -> Style {
        Style::default().fg(Color::LightRed)
    }

    /// The style of a stage status.
    pub fn status(&self, status: StageStatus) -> Style {
        match status {
            StageStatus::NotStarted | StageStatus::Skipped => self.dim(),
            StageStatus::Blocked => self.error(),
            StageStatus::Done => Style::default().fg(Color::Green),
            StageStatus::InProgress => Style::default().fg(Color::Yellow),
        }
    }
}
