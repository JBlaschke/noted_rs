//! The Help view (§9): the key list of the view it was opened from, generated from the keymap.
//!
//! `handle` and `draw` follow the rules at the top of `crate::app`.

use crate::widgets::panel::Panel;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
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
        Msg::Key(key) => {
            let action = keymap::action(ViewId::Help, *key)?;
            let page = usize::from(Panel::inner(crate::app::body_area(state)).height.max(1));
            let last = last_offset(state);
            let scroll = state.help.scroll.min(last);
            state.help.scroll = match action {
                keymap::Action::Up => scroll.saturating_sub(1),
                keymap::Action::Down => (scroll + 1).min(last),
                keymap::Action::PageUp => scroll.saturating_sub(page),
                keymap::Action::PageDown => (scroll + page).min(last),
                keymap::Action::First => 0,
                keymap::Action::Last => last,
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
    let body = Panel::new(&format!("Help: {origin:?}"), None, state.prompt.is_none()).draw(
        &state.shared.theme,
        frame,
        area,
    );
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
    let area = Panel::inner(crate::app::body_area(state));
    lines_for(state, area.width)
        .len()
        .saturating_sub(usize::from(area.height.max(1)))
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
            "Use Items (1) to rename or delete the item itself",
            width,
        );
    }
    if origin == ViewId::Items && state.items.focus() == crate::views::items::Focus::Filter {
        for hint in [
            "Type to filter",
            "Left Right Home End: move the cursor",
            "Backspace Delete: edit the filter",
            "Enter: apply the filter and go to the list",
            "Esc: leave the line, keeping the filter",
        ] {
            push_wrapped(&mut lines, hint, width);
        }
    }
    let typing =
        origin == ViewId::Items && state.items.focus() == crate::views::items::Focus::Filter;
    let bindings = keymap::bindings_for(origin);
    let controls = keymap::bindings_for(ViewId::Help);
    let key_width = bindings
        .iter()
        .chain(&controls)
        .filter_map(|b| keymap::keys_of(b, typing))
        .map(str::len)
        .max()
        .unwrap_or(0);
    let binding_row = |lines: &mut Vec<Line<'static>>, keys: &str, help: &str| {
        if width < 32 {
            push_wrapped(lines, &format!("{keys}: {help}"), width);
        } else {
            let prefix = format!("{keys:>key_width$}: ");
            let help_width = width.saturating_sub(prefix.len() as u16 + 2);
            for (i, mut line) in crate::theme::wrap(&Line::from(help), help_width)
                .into_iter()
                .enumerate()
            {
                let lead = if i == 0 {
                    prefix.clone()
                } else {
                    " ".repeat(prefix.len())
                };
                line.spans.insert(0, Span::styled(lead, theme.dim()));
                lines.push(theme.row(false, line));
            }
        }
    };
    let first_global = bindings.partition_point(|binding| binding.scope != keymap::Scope::Global);
    for (i, binding) in bindings.iter().enumerate() {
        if i == first_global {
            lines.push(Line::default());
            lines.push(theme.heading("Help controls", None, false));
            for control in &controls {
                if control.scope != keymap::Scope::Global && !bindings.contains(control) {
                    binding_row(&mut lines, control.keys, control.help);
                }
            }
            lines.push(Line::default());
            lines.push(theme.heading("Global keys", None, false));
        }
        if !keymap::visible_in_help(state, binding) {
            continue;
        }
        // `?` opens Help everywhere; the view's `F1` is the filter line's own, where `?` is text.
        if !typing
            && binding.action == keymap::Action::ViewHelp
            && binding.scope != keymap::Scope::Global
        {
            continue;
        }
        // The line's cursor keys are the ones its hint above lists.
        if typing
            && matches!(
                binding.action,
                keymap::Action::First
                    | keymap::Action::Last
                    | keymap::Action::Collapse
                    | keymap::Action::Expand
                    | keymap::Action::Open
                    | keymap::Action::Back
            )
        {
            continue;
        }
        if origin == ViewId::Item
            && (!state.item.shows_binding(binding.action)
                || (binding.action == keymap::Action::EditNeeds
                    && !state.item.shows_binding(keymap::Action::Rename)))
        {
            continue;
        }
        if let Some(keys) = keymap::keys_of(binding, typing) {
            binding_row(&mut lines, keys, binding.help);
        }
    }
    lines
}

/// Whether this view binds the action.
pub fn offers(_state: &State, action: keymap::Action) -> bool {
    use keymap::Action::*;
    matches!(action, Up | Down | First | Last | PageUp | PageDown)
}
