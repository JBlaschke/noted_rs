//! The Search view (§9): fuzzy search over titles, then tags and body text.
//!
//! `handle` and `draw` follow the rules at the top of `crate::app`.

use crossterm::event::{KeyCode, KeyModifiers};
use noted_core::{Index, ItemId, index::SearchHit};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::widgets::{List, ListState, Paragraph};
use ratatui::{
    Frame,
    style::{Modifier, Style},
    text::{Line, Span},
};
use tui_input::{Input, InputRequest};

use crate::app::{Effect, Msg, State, ViewId};
use crate::keymap::{self, Action};

/// The live query and its selected result, tracked by item id across index reloads.
#[derive(Debug, Clone, Default)]
pub struct SearchState {
    query: Input,
    hits: Vec<SearchHit>,
    selected: Option<ItemId>,
}

impl SearchState {
    pub(crate) const READY: bool = true;

    fn refresh(&mut self, index: &Index) {
        self.hits = index.search(self.query.value(), usize::MAX);
    }

    fn selected_row(&self) -> Option<usize> {
        let selected = self.selected?;
        self.hits.iter().position(|hit| hit.id == selected)
    }
}

/// Reacts to a message. For a `Msg::Key`, `None` means the view has no use for the key and
/// the global keys apply; for every other message the two are the same.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    let search = &mut state.search;
    let key = match msg {
        Msg::Go(ViewId::Search) => {
            *search = SearchState::default();
            return None;
        }
        Msg::Reloaded(_) => {
            search.refresh(&state.shared.index);
            if search.selected_row().is_none() {
                // Do not silently turn Enter into an open on a different result.
                search.selected = None;
            }
            return None;
        }
        Msg::Key(key) if (key.modifiers - KeyModifiers::SHIFT).is_empty() => *key,
        _ => return None,
    };

    let input = match key.code {
        KeyCode::Char(c) if !c.is_control() => Some(InputRequest::InsertChar(c)),
        KeyCode::Backspace => Some(InputRequest::DeletePrevChar),
        KeyCode::Delete => Some(InputRequest::DeleteNextChar),
        KeyCode::Left => Some(InputRequest::GoToPrevChar),
        KeyCode::Right => Some(InputRequest::GoToNextChar),
        _ => None,
    };
    if let Some(input) = input {
        if search
            .query
            .handle(input)
            .is_some_and(|change| change.value)
        {
            search.refresh(&state.shared.index);
            search.selected = search.hits.first().map(|hit| hit.id);
        }
        return Some(vec![]);
    }

    let last = search.hits.len().saturating_sub(1);
    let selected = search.selected_row();
    let row = match keymap::action(ViewId::Search, key)? {
        Action::ViewHelp => return Some(vec![Effect::Msg(Box::new(Msg::Go(ViewId::Help)))]),
        Action::Up => selected.map_or(last, |row| row.saturating_sub(1)),
        Action::Down => selected.map_or(0, |row| (row + 1).min(last)),
        Action::First => 0,
        Action::Last => last,
        Action::Open => {
            return Some(
                selected
                    .map(|row| Effect::Msg(Box::new(Msg::OpenItem(search.hits[row].id))))
                    .into_iter()
                    .collect(),
            );
        }
        _ => return None,
    };
    search.selected = search.hits.get(row).map(|hit| hit.id);
    Some(vec![])
}

/// Draws the view into `area` (the frame without the status line).
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    let search = &state.search;
    let [query, results] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    let [label, input] =
        Layout::horizontal([Constraint::Length(2), Constraint::Fill(1)]).areas(query);
    frame.render_widget(
        Paragraph::new("/ ").style(state.shared.theme.accent()),
        label,
    );
    if !input.is_empty() {
        let scroll = search.query.visual_scroll(usize::from(input.width - 1));
        let column = search.query.visual_cursor().saturating_sub(scroll) as u16;
        frame.render_widget(
            Paragraph::new(search.query.value()).scroll((0, scroll as u16)),
            input,
        );
        frame.set_cursor_position((input.x + column, input.y));
    }

    if search.hits.is_empty() {
        let text = if search.query.value().trim().is_empty() {
            "type to search titles, tags and body text"
        } else {
            "no matches - edit the query"
        };
        state.shared.theme.empty(frame, results, text);
        return;
    }

    // Start each draw with the selected row visible, even after a resize or reordering.
    let rows = search.hits.iter().filter_map(|hit| {
        let title = &state.shared.index.get(&hit.id)?.title;
        Some(result_row(
            title,
            hit.snippet.as_deref(),
            search.query.value(),
            search.selected == Some(hit.id),
            results.width,
            &state.shared.theme,
        ))
    });
    let list = List::new(rows);
    let mut selection = ListState::default().with_selected(search.selected_row());
    frame.render_stateful_widget(list, results, &mut selection);
}

fn result_row(
    title: &str,
    snippet: Option<&str>,
    query: &str,
    selected: bool,
    width: u16,
    theme: &crate::theme::Theme,
) -> Line<'static> {
    let text = snippet.map_or_else(|| title.to_owned(), |s| format!("{title} - {s}"));
    let width = usize::from(width.saturating_sub(2));
    let text = theme.truncate(&text.replace(['\n', '\r', '\t'], " "), width);
    let Some(snippet) = snippet else {
        return theme.row(selected, Line::from(text));
    };
    let query = query.trim().to_lowercase();
    let prefix = title.to_lowercase().len() + 3;
    let start = snippet
        .to_lowercase()
        .find(&query)
        .map(|offset| prefix + offset);
    let mut line = Line::default();
    let mut offset = 0;
    for g in Line::from(text.as_str()).styled_graphemes(Style::default()) {
        let end = offset + g.symbol.to_lowercase().len();
        let style = if start.is_some_and(|i| offset < i + query.len() && end > i) {
            theme.accent().add_modifier(Modifier::UNDERLINED)
        } else if offset >= prefix {
            theme.dim()
        } else {
            Style::default()
        };
        if let Some(last) = line.spans.last_mut()
            && last.style == style
        {
            last.content.to_mut().push_str(g.symbol);
        } else {
            line.push_span(Span::styled(g.symbol.to_owned(), style));
        }
        offset = end;
    }
    theme.row(selected, line)
}
