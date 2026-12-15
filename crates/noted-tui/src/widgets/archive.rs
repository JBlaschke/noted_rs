//! Read-only presentation of a verified archive. Only an explicit save exports its bytes.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::Hash;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;

use crate::app::{Effect, State, frame_parts};
use crate::theme::Theme;
use crate::widgets::prompt::{self, Answer, Prompt};
use crate::worker::Job;

#[derive(Debug, Clone)]
pub(crate) struct Preview {
    hash: Hash,
    text: String,
    rows: Vec<Line<'static>>,
    offset: usize,
    details_offset: Option<usize>,
    pub(crate) destination: Option<Prompt>,
}

impl Preview {
    pub(crate) fn new(hash: Hash, text: String, width: u16) -> Self {
        let mut preview = Self {
            hash,
            text,
            offset: 0,
            details_offset: None,
            rows: vec![],
            destination: None,
        };
        preview.resize(width);
        preview
    }

    pub(crate) fn resize(&mut self, width: u16) {
        self.rows = self
            .text
            .lines()
            .flat_map(|line| crate::theme::wrap(&Line::from(line), width.max(1)))
            .collect();
    }

    pub(crate) fn reading_details(&self) -> bool {
        self.details_offset.is_some()
    }

    pub(crate) fn draw(&self, theme: &Theme, frame: &mut Frame, area: Rect, details: &[Line<'_>]) {
        let [heading, body] = preview_panels(area);
        let reading = self.reading_details() && !details.is_empty();
        let controls = if reading {
            "error details | j/k scroll"
        } else if area.width >= 52 {
            "archive preview | s save as | Esc close | j/k scroll"
        } else {
            "s save | Esc close | j/k scroll"
        };
        frame.render_widget(Paragraph::new(controls), heading);
        let (rows, offset) = if reading {
            (details, self.details_offset.unwrap_or_default())
        } else {
            (self.rows.as_slice(), self.offset)
        };
        let offset = offset.min(rows.len().saturating_sub(body.height.into()));
        let visible: Vec<_> = rows
            .iter()
            .skip(offset)
            .take(body.height.into())
            .cloned()
            .collect();
        frame.render_widget(Paragraph::new(visible), body);
        if let Some(prompt) = &self.destination {
            prompt::draw(prompt, theme, frame, area);
        }
    }
}

fn preview_panels(area: Rect) -> [Rect; 2] {
    Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area)
}

pub(crate) fn key(state: &mut State, key: KeyEvent) -> Vec<Effect> {
    let (width, height) = state.shared.size;
    let parts = frame_parts(state, Rect::new(0, 0, width, height));
    let [_, content] = preview_panels(parts.body);
    let details_len = parts.details.len();
    let Some(preview) = &mut state.preview else {
        return vec![];
    };
    if let Some(prompt) = &mut preview.destination {
        if let Some(answer) = prompt::handle_key(prompt, key) {
            preview.destination = None;
            if let Answer::Text(path) = answer
                && !path.is_empty()
            {
                return vec![Effect::Job(Job::SaveBlob(preview.hash, path.into()))];
            }
        }
        return vec![];
    }
    if !(key.modifiers - KeyModifiers::SHIFT).is_empty() {
        return vec![];
    }
    let height = content.height;
    if details_len == 0 {
        preview.details_offset = None;
    }
    match key.code {
        KeyCode::Char('m') if details_len > 0 => {
            preview.details_offset = if preview.reading_details() {
                None
            } else {
                Some(0)
            }
        }
        KeyCode::Esc | KeyCode::Char('q') if preview.reading_details() => {
            preview.details_offset = None
        }
        KeyCode::Esc | KeyCode::Char('q') => state.preview = None,
        KeyCode::Char('s') => {
            preview.details_offset = None;
            preview.destination = Some(Prompt::line(
                state.view,
                "archive-save",
                "save raw archive as (new file)",
                "",
            ))
        }
        code => {
            let (offset, count) = match &mut preview.details_offset {
                Some(offset) => (offset, details_len),
                None => (&mut preview.offset, preview.rows.len()),
            };
            let last = count.saturating_sub(height.into());
            let current = (*offset).min(last);
            *offset = match code {
                KeyCode::Down | KeyCode::Char('j') => current.saturating_add(1).min(last),
                KeyCode::Up | KeyCode::Char('k') => current.saturating_sub(1),
                KeyCode::PageDown => current.saturating_add(height.into()).min(last),
                KeyCode::PageUp => current.saturating_sub(height.into()),
                KeyCode::Home => 0,
                KeyCode::End => last,
                _ => current,
            };
        }
    }
    vec![]
}
