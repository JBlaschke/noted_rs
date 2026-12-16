//! The Help view (§9): the key list of the view it was opened from, generated from the keymap.
//!
//! `handle` and `draw` follow the rules at the top of `crate::app`.

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;

use crate::app::{Effect, Msg, State, ViewId};
use crate::keymap;

/// The scroll position in the originating view's key list.
#[derive(Debug, Clone, Default)]
pub struct HelpState {
    scroll: usize,
}

impl HelpState {
    pub(crate) const READY: bool = true;
}

/// Reacts to a message. For a `Msg::Key`, `None` means the view has no use for the key and
/// the global keys apply; for every other message the two are the same.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    match msg {
        Msg::Go(ViewId::Help) => state.help.scroll = 0,
        Msg::Resize { .. } if state.view == ViewId::Help => {
            state.help.scroll = state.help.scroll.min(last_offset(state));
        }
        Msg::Key(key) if (key.modifiers - KeyModifiers::SHIFT).is_empty() => {
            let page = usize::from(crate::app::body_area(state).height.saturating_sub(1).max(1));
            let last = last_offset(state);
            let scroll = state.help.scroll.min(last);
            state.help.scroll = match key.code {
                KeyCode::Up => scroll.saturating_sub(1),
                KeyCode::Down => (scroll + 1).min(last),
                KeyCode::PageUp => scroll.saturating_sub(page),
                KeyCode::PageDown => (scroll + page).min(last),
                KeyCode::Home => 0,
                KeyCode::End => last,
                _ => return None,
            };
            return Some(vec![]);
        }
        _ => (),
    }
    None
}

/// Draws the view into `area` (the frame without the status line).
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    let origin = origin(state);
    let [heading, body] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    let title = format!("Help: {origin:?}");
    frame.render_widget(state.shared.theme.heading(&title, None, true), heading);

    let lines = lines_for(state, body.width);
    let height = usize::from(body.height);
    let offset = state.help.scroll.min(lines.len().saturating_sub(height));
    let text = lines
        .into_iter()
        .skip(offset)
        .take(height)
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(text), body);
}

fn origin(state: &State) -> ViewId {
    state.back.last().map(|d| d.view).unwrap_or_default()
}

fn last_offset(state: &State) -> usize {
    let area = crate::app::body_area(state);
    lines_for(state, area.width)
        .len()
        .saturating_sub(usize::from(area.height.saturating_sub(1).max(1)))
}

fn lines_for(state: &State, width: u16) -> Vec<Line<'static>> {
    let origin = origin(state);
    if width == 0 {
        return Vec::new();
    }
    let theme = &state.shared.theme;
    let mut lines = Vec::new();
    let push_wrapped = |lines: &mut Vec<Line<'static>>, text: &str, width: u16| {
        if width < 16 {
            lines.extend(crate::theme::wrap(&Line::from(text), width));
            return;
        }
        lines.extend(
            crate::theme::wrap(&Line::from(text), width.saturating_sub(2))
                .into_iter()
                .map(|l| theme.row(false, l)),
        );
    };
    push_wrapped(&mut lines, "Up/Down: scroll", width);
    if origin == ViewId::Item {
        push_wrapped(
            &mut lines,
            "Use Tree (1) to rename or delete the item itself",
            width,
        );
    }
    if origin == ViewId::Search {
        for hint in [
            "Type to search",
            "Left Right: move the query cursor",
            "Backspace Delete: edit the query",
        ] {
            push_wrapped(&mut lines, hint, width);
        }
    }
    let bindings = keymap::bindings_for(origin);
    let first_global = bindings.partition_point(|binding| binding.scope != keymap::Scope::Global);
    for (i, binding) in bindings.iter().enumerate() {
        if i == first_global {
            lines.push(Line::default());
            lines.push(theme.heading("Help controls", None, false));
            for control in keymap::bindings_for(ViewId::Help) {
                if control.scope != keymap::Scope::Global && !bindings.contains(&control) {
                    push_wrapped(
                        &mut lines,
                        &format!("{}: {}", control.keys, control.help),
                        width,
                    );
                }
            }
            lines.push(Line::default());
            lines.push(theme.heading("Global keys", None, false));
        }
        if !keymap::visible_in_help(state, binding) {
            continue;
        }
        if origin == ViewId::Item && !state.item.shows_binding(binding.action) {
            continue;
        }
        let keys = binding
            .keys
            .split_whitespace()
            .filter(|key| origin != ViewId::Search || (key.chars().count() > 1 && *key != "Space"))
            .collect::<Vec<_>>()
            .join(" ");
        if !keys.is_empty() {
            push_wrapped(&mut lines, &format!("{keys}: {}", binding.help), width);
        }
    }
    lines
}

/// Whether this view binds the action.
pub fn offers(_state: &State, action: crate::keymap::Action) -> bool {
    // v1.1 adapter: WP-111b replaces this body.
    crate::keymap::BINDINGS.iter().any(|binding| binding.action == action && matches!(binding.scope, crate::keymap::Scope::Views(views) if views.contains(&ViewId::Help)))
}
