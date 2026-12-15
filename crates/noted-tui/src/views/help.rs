//! The Help view (§9): the key list of the view it was opened from, generated from the keymap.
//!
//! `handle` and `draw` follow the rules at the top of `crate::app`.

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthChar;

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
    frame.render_widget(Paragraph::new(format!("Help: {origin:?}")), heading);

    let lines = lines_for(state, body.width);
    let height = usize::from(body.height);
    let offset = state.help.scroll.min(lines.len().saturating_sub(height));
    let text = lines
        .into_iter()
        .skip(offset)
        .take(height)
        .collect::<Vec<_>>()
        .join("\n");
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

fn lines_for(state: &State, width: u16) -> Vec<String> {
    let origin = origin(state);
    if width == 0 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    push_wrapped(&mut lines, "Up/Down: scroll", width.into());
    if origin == ViewId::Item {
        push_wrapped(
            &mut lines,
            "Use Tree (1) to rename or delete the item itself",
            width.into(),
        );
    }
    if origin == ViewId::Search {
        for hint in [
            "Type to search",
            "Left Right: move the query cursor",
            "Backspace Delete: edit the query",
        ] {
            push_wrapped(&mut lines, hint, width.into());
        }
    }
    let bindings = keymap::bindings_for(origin);
    let first_global = bindings.partition_point(|binding| binding.scope != keymap::Scope::Global);
    for (i, binding) in bindings.iter().enumerate() {
        if i == first_global {
            push_wrapped(&mut lines, "Help controls", width.into());
            for control in keymap::bindings_for(ViewId::Help) {
                if control.scope != keymap::Scope::Global && !bindings.contains(&control) {
                    push_wrapped(
                        &mut lines,
                        &format!("{}: {}", control.keys, control.help),
                        width.into(),
                    );
                }
            }
            push_wrapped(&mut lines, "Global keys", width.into());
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
            push_wrapped(
                &mut lines,
                &format!("{keys}: {}", binding.help),
                width.into(),
            );
        }
    }
    lines
}

// Wrap first at word boundaries, splitting long tokens only when they cannot fit on one line.
fn push_wrapped(lines: &mut Vec<String>, text: &str, width: usize) {
    use unicode_width::UnicodeWidthStr;

    let mut line = String::new();
    let mut columns = 0;
    for word in text.split_whitespace() {
        if !line.is_empty() {
            if columns + 1 + word.width() > width {
                lines.push(std::mem::take(&mut line));
                columns = 0;
            } else {
                line.push(' ');
                columns += 1;
            }
        }
        for ch in word.chars() {
            let columns_needed = ch.width().unwrap_or(0);
            if !line.is_empty() && columns + columns_needed > width {
                lines.push(std::mem::take(&mut line));
                columns = 0;
            }
            line.push(ch);
            columns += columns_needed;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
}
