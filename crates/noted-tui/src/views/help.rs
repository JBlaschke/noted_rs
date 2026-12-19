//! The Help view (§9): the key list of the view it was opened from, generated from the keymap.
//!
//! `handle` and `draw` follow the rules at the top of `crate::app`.

use crate::widgets::panel::Panel;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::app::{Effect, Msg, SizeClass, State, ViewId};
use crate::keymap;

/// The empty cells between the two columns of the wide layout.
const GAP: u16 = 3;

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
            let page = window(state, Panel::inner(crate::app::body_area(state)));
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
    let page = Page::new(state, body);
    let height = usize::from(body.height);
    let offset = state
        .help
        .scroll
        .min(page.lines.len().saturating_sub(page.window));
    let columns = page.columns(offset);
    let count = u16::try_from(columns.len()).unwrap_or(1).max(1);
    let width = if count == 1 {
        body.width
    } else {
        (body.width.saturating_sub(GAP)) / count
    };
    for (i, text) in columns.into_iter().enumerate() {
        let x = body.x + u16::try_from(i).unwrap_or(0) * (width + GAP);
        let rect = Rect {
            x,
            width: width.min(body.x + body.width - x),
            height: body.height.min(u16::try_from(height).unwrap_or(u16::MAX)),
            ..body
        };
        frame.render_widget(Paragraph::new(text), rect);
    }
}

/// The text of Help for one body: one column, or two in the wide classes (§9 "Sync and Help").
struct Page {
    lines: Vec<Line<'static>>,
    /// The number of lines that the columns show together.
    window: usize,
    height: usize,
    two: bool,
}

impl Page {
    fn new(state: &State, inner: Rect) -> Self {
        let height = usize::from(inner.height.max(1));
        let two = state.shared.class() != SizeClass::Compact && inner.width >= 2 * 16 + GAP;
        if !two {
            return Self {
                lines: lines_for(state, inner.width, true),
                window: height,
                height,
                two,
            };
        }
        let width = (inner.width - GAP) / 2;
        let mut lines = lines_for(state, width, false);
        if lines.len() > 2 * height {
            let mut hint = hint_lines(state, width);
            hint.append(&mut lines);
            lines = hint;
        }
        Self {
            lines,
            window: 2 * height,
            height,
            two,
        }
    }

    /// What each column shows with the first line `offset`.
    fn columns(&self, offset: usize) -> Vec<Vec<Line<'static>>> {
        if !self.two {
            return vec![
                self.lines
                    .iter()
                    .skip(offset)
                    .take(self.height)
                    .cloned()
                    .collect(),
            ];
        }
        if self.lines.len() <= self.window {
            let at = balanced_split(&self.lines, self.height);
            let skip = usize::from(self.lines.get(at).is_some_and(|l| l.width() == 0));
            return vec![
                self.lines[..at].to_vec(),
                self.lines[(at + skip).min(self.lines.len())..].to_vec(),
            ];
        }
        let shown: Vec<_> = self
            .lines
            .iter()
            .skip(offset)
            .take(self.window)
            .cloned()
            .collect();
        let at = self.height.min(shown.len());
        vec![shown[..at].to_vec(), shown[at..].to_vec()]
    }
}

/// Where a list that fits two columns is cut: near the middle, at a blank line between two
/// groups when there is one close by, and never taller than a column.
fn balanced_split(lines: &[Line<'_>], height: usize) -> usize {
    let mid = lines.len().div_ceil(2);
    let reach = lines.len() / 4;
    let at = (mid.saturating_sub(reach)..=(mid + reach).min(lines.len().saturating_sub(1)))
        .filter(|&i| lines[i].width() == 0)
        .min_by_key(|&i| i.abs_diff(mid))
        .unwrap_or(mid);
    let rest = lines.len() - at - usize::from(at < lines.len() && lines[at].width() == 0);
    if at > height || rest > height {
        mid
    } else {
        at
    }
}

fn origin(state: &State) -> ViewId {
    state.back.last().map(|d| d.view).unwrap_or_default()
}

/// The number of lines that one screen of the list shows.
fn window(state: &State, inner: Rect) -> usize {
    Page::new(state, inner).window
}

fn last_offset(state: &State) -> usize {
    let page = Page::new(state, Panel::inner(crate::app::body_area(state)));
    page.lines.len().saturating_sub(page.window)
}

fn hint_lines(state: &State, width: u16) -> Vec<Line<'static>> {
    let theme = &state.shared.theme;
    if width < 16 {
        return crate::theme::wrap(&Line::from("Up/Down: scroll"), width);
    }
    crate::theme::wrap(&Line::from("Up/Down: scroll"), width.saturating_sub(2))
        .into_iter()
        .map(|l| theme.row(false, l))
        .collect()
}

fn lines_for(state: &State, width: u16, hint: bool) -> Vec<Line<'static>> {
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
    if hint {
        push_wrapped(&mut lines, "Up/Down: scroll", width);
    }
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

/// Whether this view binds the action: a scroll key only where there is something to scroll
/// that way (UI3-5).
pub fn offers(state: &State, action: keymap::Action) -> bool {
    use keymap::Action::*;
    let scroll = state.help.scroll.min(last_offset(state));
    match action {
        Up | First | PageUp => scroll > 0,
        Down | Last | PageDown => scroll < last_offset(state),
        _ => false,
    }
}
