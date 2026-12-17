//! The docked command section and the closed view hints.
use super::prompt::{self, Prompt};
use crate::{
    State,
    app::ViewId,
    keymap::{self, Action},
    views,
};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
};

pub(crate) fn open_prompt(state: &State) -> Option<&Prompt> {
    state
        .prompt
        .as_ref()
        .or_else(|| state.preview.as_ref()?.destination.as_ref())
}

/// Returns the height of the command section given the whole body height.
pub fn height(state: &State, body: u16) -> u16 {
    let Some(prompt) = open_prompt(state) else {
        return 1;
    };
    // The archive destination must remain editable alongside its full-error reader (SEC-5).
    let cap = if state.preview.is_some() {
        (body / 2).max(3).min(body)
    } else {
        (body / 2).min(body.saturating_sub(6))
    };
    prompt.height().min(cap)
}

/// Draws the hint row or its open composer in the allocated section.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    if area.is_empty() {
        return;
    }
    if let Some(p) = open_prompt(state) {
        prompt::draw(p, &state.shared.theme, frame, area);
    } else {
        frame.render_widget(hint_line(state, area.width), area);
    }
}

fn hint_entries(state: &State) -> Vec<(&'static str, &'static str)> {
    if state.preview.is_some() {
        return vec![("j/k", "scroll"), ("s", "save"), ("esc", "back")];
    }
    let available = keymap::available(state);
    use Action::*;
    let priority: &[(Action, &str)] = match state.view {
        ViewId::Tree => &[
            (AddSibling, "add"),
            (AddTodo, "todo"),
            (AddChildTodo, "child todo"),
            (Edit, "edit"),
            (Tick, "tick"),
        ],
        ViewId::Item => &[
            (Edit, "edit"),
            (Tick, "tick"),
            (NextTab, "region"),
            (OpenLink, "open"),
            (Back, "back"),
        ],
        ViewId::Todos => &[
            (Edit, "edit"),
            (Tick, "tick"),
            (NextTab, "next tab"),
            (Sort, "sort"),
            (FilterTag, "filter"),
        ],
        ViewId::Board | ViewId::Workflows => &[],
        ViewId::Search => &[(Open, "open"), (Back, "back")],
        ViewId::Sync => &[
            (SyncNow, "sync"),
            (Open, "show"),
            (Restore, "restore"),
            (Back, "back"),
        ],
        ViewId::Help => &[(Down, "scroll"), (Back, "back")],
        ViewId::Editor => return views::editor::hints(state),
    };
    priority
        .iter()
        .copied()
        .chain([(Palette, "commands"), (ViewHelp, "help")])
        .filter(|(action, _)| state.view != ViewId::Item || state.item.shows_binding(*action))
        .filter_map(|(action, label)| {
            let (_, key) = available.iter().find(|(b, _)| b.action == action)?;
            let key = match *key {
                "Space" => "space",
                "Enter" => "enter",
                "Esc" => "esc",
                "Tab" => "tab",
                "Down" => "down",
                key => key,
            };
            Some((key, label))
        })
        .collect()
}

fn hint_line(state: &State, width: u16) -> Line<'static> {
    let theme = &state.shared.theme;
    let entries = hint_entries(state);
    let mut suffix = entries.len().saturating_sub(1);
    if suffix > 0 && entries[suffix - 1].1 == "commands" {
        suffix -= 1;
    }
    let size = |(key, label): &(&str, &str)| key.len() + 1 + label.len();
    let width = usize::from(width);
    let mut tail = &entries[suffix..];
    let mut reserved = tail.iter().map(|e| size(e) + 3).sum::<usize>();
    while !tail.is_empty() && reserved.saturating_sub(3) > width {
        reserved -= size(&tail[0]) + 3;
        tail = &tail[1..];
    }
    let mut used = 0;
    let prefix = entries[..suffix].iter().take_while(|e| {
        used += size(e) + 3;
        used + reserved <= width + 3
    });
    let mut line = Line::default();
    for &(key, label) in prefix.chain(tail) {
        if !line.spans.is_empty() {
            line.push_span(Span::styled(theme.separator(), theme.dim()));
        }
        line.push_span(key);
        line.push_span(Span::styled(format!(" {label}"), theme.dim()));
    }
    line
}
