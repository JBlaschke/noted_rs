// Stub of WP-101a: WP-117b implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Effect, Msg, State, keymap::Action};
use ratatui::{Frame, layout::Rect};
/// State of the Workflows view.
#[derive(Clone, Debug, Default)]
pub struct WorkflowsState {}
/// Handles messages delivered to the Workflows view.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    // v1.1 adapter: WP-117b replaces this body.
    None
}
/// Draws Workflows in the current frame.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    // v1.1 adapter: WP-117b replaces this body.
    frame.render_widget(state.shared.theme.heading("Workflows", None, true), area);
}
/// Whether the view offers this action.
pub fn offers(state: &State, action: Action) -> bool {
    // v1.1 adapter: WP-117b replaces this body.
    false
}
