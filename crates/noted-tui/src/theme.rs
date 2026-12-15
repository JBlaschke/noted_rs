//! Glyphs and styles, in the Unicode and the ASCII form (§9).

// Stub of WP-00: WP-20 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use noted_core::{Kind, StageStatus, TodoState};
use ratatui::style::Style;

/// How to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Theme {
    /// Use ASCII characters only (`ui.ascii`, `--ascii`).
    pub ascii: bool,
}

impl Theme {
    /// The glyph of a stage status: `○ ◐ ⊘ ● ⊖`, in ASCII `[ ] [~] [!] [x] [-]`.
    pub fn stage(&self, status: StageStatus) -> &'static str {
        todo!()
    }

    /// The glyph of a todo row: that of its first open stage, or of its state when it is done
    /// or cancelled.
    pub fn todo(&self, state: TodoState, active: bool, blocked: bool) -> &'static str {
        todo!()
    }

    /// The glyph of an item kind in the tree.
    pub fn kind(&self, kind: Kind) -> &'static str {
        todo!()
    }

    /// The glyphs of a tree row that is collapsed, expanded or has no children.
    pub fn fold(&self, expanded: Option<bool>) -> &'static str {
        todo!()
    }

    /// The filled and the empty cell of a progress bar: `▰` and `▱`, in ASCII `#` and `.`.
    pub fn bar_cells(&self) -> (&'static str, &'static str) {
        todo!()
    }

    /// The character that ends a text that was cut: `…`, in ASCII `~`.
    pub fn ellipsis(&self) -> &'static str {
        todo!()
    }

    /// The style of the selected row.
    pub fn selected(&self) -> Style {
        todo!()
    }

    /// The style of secondary text (ids, dates, hints).
    pub fn dim(&self) -> Style {
        todo!()
    }

    /// The style of an error message.
    pub fn error(&self) -> Style {
        todo!()
    }

    /// The style of a stage status.
    pub fn status(&self, status: StageStatus) -> Style {
        todo!()
    }
}
