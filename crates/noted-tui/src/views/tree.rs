//! The Tree view (§9): the item tree with progress and a preview of the selected item.
//!
//! `handle` and `draw` follow the rules at the top of `crate::app`.

// Stub of WP-00: WP-21 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use ratatui::Frame;
use ratatui::layout::Rect;

use crate::app::{Effect, Msg, State};

/// The state of the Tree view. WP-21 adds the fields it needs; every field has a default.
#[derive(Debug, Clone, Default)]
pub struct TreeState {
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
