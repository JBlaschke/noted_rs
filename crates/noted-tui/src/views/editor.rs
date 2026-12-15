// Stub of WP-00: WP-86 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]
//! WP-86 fills in `handle`, `draw`, `hints` and `unsaved_text`. `OpenEditor(id, hash)`
//! establishes the observed revision and requests `LoadItem`. `ItemLoaded` supplies the body;
//! `Reloaded` announces outside changes. The active editor owns `Key` and `Paste` except when
//! its prompt owns input; `PromptDone` returns the answer. Submit `Effect::Op` with owner
//! `Editor` and `OpRequest::Update` for `OpDone`, or `Effect::WriteDraft` for `DraftWritten`.
//! The terminal also persists `unsaved_text` before reporting an interrupted edit.

use noted_core::{Hash, ItemId};
use ratatui::{Frame, layout::Rect, widgets::Paragraph};
use ratatui_textarea::TextArea;

use crate::{Effect, Msg, State};

/// The body editor and the revision from which it was opened.
#[derive(Clone, Debug, Default)]
pub struct EditorState {
    target: Option<(ItemId, Hash)>,
    input: Option<TextArea<'static>>,
}

/// Handle editor input and store replies.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    if let Msg::OpenEditor(id, hash) = msg {
        state.editor.target = Some((*id, *hash));
        return Some(vec![Effect::LoadItem(*id)]);
    }
    if matches!(msg, Msg::Key(k) if k.code == crossterm::event::KeyCode::Esc) {
        return Some(vec![Effect::Msg(Box::new(Msg::Back))]);
    }
    None
}

/// Render the editor composer in the body of the frame.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    frame.render_widget(
        Paragraph::new("Body editor").block(state.shared.theme.composer("Editor")),
        area,
    );
}

/// Editor-specific hint entries, in priority order.
pub fn hints(state: &State) -> Vec<(&'static str, &'static str)> {
    vec![("esc", "back")]
}

/// The exact unsaved body, if interrupting would otherwise lose work.
pub fn unsaved_text(state: &EditorState) -> Option<String> {
    None
}
