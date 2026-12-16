// Stub of WP-101a: WP-117a implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Effect, Msg, State, keymap::Action};
use ratatui::{Frame, layout::Rect};
/// State of the Board view.
#[derive(Clone, Debug, Default)]
pub struct BoardState {}
/// Handles messages delivered to the Board view.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    // v1.1 adapter: WP-117a replaces this body.
    None
}
/// Draws Board in the current frame.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    // v1.1 adapter: WP-117a replaces this body.
    frame.render_widget(state.shared.theme.heading("Board", None, true), area);
}
/// Whether the view offers this action.
pub fn offers(state: &State, action: Action) -> bool {
    // v1.1 adapter: WP-117a replaces this body.
    false
}
