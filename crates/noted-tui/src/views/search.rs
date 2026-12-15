//! The Search view (§9): fuzzy search over titles, then tags and body text.
//!
//! `handle` and `draw` follow the rules at the top of `crate::app`.

// Stub of WP-00: WP-24 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use ratatui::Frame;
use ratatui::layout::Rect;

use crate::app::{Effect, Msg, State};

/// The state of the Search view. WP-24 adds the fields it needs; every field has a default.
#[derive(Debug, Clone, Default)]
pub struct SearchState {
    _private: (),
}

/// Reacts to a message. For a `Msg::Key`, `None` means the view has no use for the key and
/// the global keys apply; for every other message the two are the same.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    None
}

/// Draws the view into `area` (the frame without the status line).
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    todo!()
}
