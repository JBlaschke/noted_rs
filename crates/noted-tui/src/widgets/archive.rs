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
    destination: Option<Prompt>,
}

impl Preview {
    pub(crate) fn new(hash: Hash, text: String, width: u16) -> Self {
        let mut preview = Self {
            hash,
            text,
            offset: 0,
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

    fn last_offset(&self, height: u16) -> usize {
        self.rows.len().saturating_sub(height.into())
    }

    pub(crate) fn draw(&self, theme: &Theme, frame: &mut Frame, area: Rect) {
        let [heading, body] = preview_panels(area);
        let controls = if area.width >= 52 {
            "archive preview | s save as | Esc close | j/k scroll"
        } else {
            "s save | Esc close | j/k scroll"
        };
        frame.render_widget(Paragraph::new(controls), heading);
        let offset = self.offset.min(self.last_offset(body.height));
        let visible: Vec<_> = self
            .rows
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
    let ([body, _], _) = frame_parts(state, Rect::new(0, 0, width, height));
    let [_, content] = preview_panels(body);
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
    let last = preview.last_offset(height);
    let offset = preview.offset.min(last);
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => state.preview = None,
        KeyCode::Char('s') => {
            preview.destination = Some(Prompt::line(
                state.view,
                "archive-save",
                "save raw archive as (new file)",
                "",
            ))
        }
        KeyCode::Down | KeyCode::Char('j') => preview.offset = offset.saturating_add(1).min(last),
        KeyCode::Up | KeyCode::Char('k') => preview.offset = offset.saturating_sub(1),
        KeyCode::PageDown => preview.offset = offset.saturating_add(height.into()).min(last),
        KeyCode::PageUp => preview.offset = offset.saturating_sub(height.into()),
        KeyCode::Home => preview.offset = 0,
        KeyCode::End => preview.offset = last,
        _ => (),
    }
    vec![]
}
