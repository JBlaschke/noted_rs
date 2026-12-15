//! The modal prompts: a one-line text field, a yes/no question and a choice from a list.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::app::ViewId;
use crate::theme::Theme;

/// An open prompt. While `State::prompt` holds one, it gets every key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    /// The view that opened it; the answer goes there as `Msg::PromptDone`.
    pub owner: ViewId,
    /// The view's name for the question, returned with the answer.
    pub tag: &'static str,
    /// The question, one line.
    pub title: String,
    /// What is asked.
    pub kind: PromptKind,
}

/// The kinds of prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptKind {
    /// A one-line text field. `Enter` answers `Answer::Text`.
    Line {
        /// The text so far.
        text: String,
        /// The cursor as a character index into `text`.
        cursor: usize,
    },
    /// A question. `y` or `Enter` answers `Answer::Yes`; `n` cancels.
    Confirm,
    /// A list to choose from. `Enter` answers `Answer::Choice`.
    Choice {
        /// The entries.
        options: Vec<String>,
        /// The index of the selected entry.
        selected: usize,
    },
}

/// The answer to a prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The text of a `Line` prompt.
    Text(String),
    /// A `Confirm` prompt was confirmed.
    Yes,
    /// The index of the chosen entry of a `Choice` prompt.
    Choice(usize),
    /// `Esc`, or `n` in a `Confirm` prompt.
    Cancelled,
}

impl Prompt {
    /// A text prompt that starts with `initial`, the cursor at its end.
    pub fn line(owner: ViewId, tag: &'static str, title: &str, initial: &str) -> Prompt {
        Prompt {
            owner,
            tag,
            title: title.to_string(),
            kind: PromptKind::Line {
                text: initial.to_string(),
                cursor: initial.chars().count(),
            },
        }
    }

    /// A yes/no question.
    pub fn confirm(owner: ViewId, tag: &'static str, title: &str) -> Prompt {
        Prompt {
            owner,
            tag,
            title: title.to_string(),
            kind: PromptKind::Confirm,
        }
    }

    /// A choice from `options`, with the entry `selected` marked.
    pub fn choice(
        owner: ViewId,
        tag: &'static str,
        title: &str,
        options: Vec<String>,
        selected: usize,
    ) -> Prompt {
        let selected = selected.min(options.len().saturating_sub(1));
        Prompt {
            owner,
            tag,
            title: title.to_string(),
            kind: PromptKind::Choice { options, selected },
        }
    }
}

/// Gives a key to the prompt; `Some` when the key answered or cancelled it.
pub fn handle_key(prompt: &mut Prompt, key: KeyEvent) -> Option<Answer> {
    if key.kind == KeyEventKind::Release || !(key.modifiers - KeyModifiers::SHIFT).is_empty() {
        return None;
    }
    if key.code == KeyCode::Esc {
        return Some(Answer::Cancelled);
    }
    match &mut prompt.kind {
        PromptKind::Line { text, cursor } => {
            let len = text.chars().count();
            *cursor = (*cursor).min(len);
            let byte = text
                .char_indices()
                .nth(*cursor)
                .map_or(text.len(), |(i, _)| i);
            match key.code {
                KeyCode::Enter => return Some(Answer::Text(text.clone())),
                KeyCode::Left => *cursor = cursor.saturating_sub(1),
                KeyCode::Right => *cursor = (*cursor + 1).min(len),
                KeyCode::Home => *cursor = 0,
                KeyCode::End => *cursor = len,
                KeyCode::Char(c) if !c.is_control() => {
                    text.insert(byte, c);
                    *cursor += 1;
                }
                KeyCode::Backspace if *cursor > 0 => {
                    let prev = text[..byte].char_indices().next_back()?.0;
                    text.drain(prev..byte);
                    *cursor -= 1;
                }
                KeyCode::Delete if byte < text.len() => {
                    text.remove(byte);
                }
                _ => (),
            }
        }
        PromptKind::Confirm => {
            return match key.code {
                KeyCode::Char('y' | 'Y') => Some(Answer::Yes),
                KeyCode::Char('n' | 'N') | KeyCode::Enter => Some(Answer::Cancelled),
                _ => None,
            };
        }
        PromptKind::Choice { options, selected } => {
            let last = options.len().saturating_sub(1);
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => *selected = selected.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => {
                    *selected = selected.saturating_add(1).min(last)
                }
                KeyCode::Home => *selected = 0,
                KeyCode::End => *selected = last,
                KeyCode::Enter if *selected < options.len() => {
                    return Some(Answer::Choice(*selected));
                }
                _ => (),
            }
        }
    }
    None
}

/// Draws the prompt over the lower part of `area`.
pub fn draw(prompt: &Prompt, theme: &Theme, frame: &mut Frame, area: Rect) {
    let mut lines = vec![Line::styled(&*prompt.title, theme.dim())];
    let mut scroll = 0;
    match &prompt.kind {
        PromptKind::Confirm => lines.push(Line::from("[y] yes   [n/Enter] no")),
        PromptKind::Line { text, cursor } => {
            let byte = text
                .char_indices()
                .nth(*cursor)
                .map_or(text.len(), |(i, _)| i);
            let (left, right) = text.split_at(byte);
            let end = right.chars().next().map_or(0, char::len_utf8);
            let cell = if end == 0 { " " } else { &right[..end] };
            scroll = (left.width() + cell.width()).saturating_sub(area.width.into());
            lines.push(Line::from(vec![
                Span::raw(left),
                Span::styled(cell, theme.selected()),
                Span::raw(&right[end..]),
            ]));
        }
        PromptKind::Choice { options, selected } => {
            let count = usize::from(area.height.saturating_sub(1));
            let start = selected.saturating_add(1).saturating_sub(count);
            for (i, option) in options.iter().enumerate().skip(start).take(count) {
                lines.push(if i == *selected {
                    Line::styled(option.as_str(), theme.selected())
                } else {
                    Line::from(option.as_str())
                });
            }
        }
    }
    let height = usize::from(area.height).min(lines.len()) as u16;
    let panel = Rect::new(area.x, area.bottom() - height, area.width, height);
    frame.render_widget(Clear, panel);
    for (i, line) in lines.into_iter().take(height.into()).enumerate() {
        let offset = if i == 1 {
            u16::try_from(scroll).unwrap_or(u16::MAX)
        } else {
            0
        };
        frame.render_widget(
            Paragraph::new(line).scroll((0, offset)),
            Rect::new(panel.x, panel.y + i as u16, panel.width, 1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(prompt: &mut Prompt, code: KeyCode) -> Option<Answer> {
        handle_key(prompt, KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn answers_and_cancellation() {
        let owner = ViewId::Tree;
        let mut choice = Prompt::choice(
            owner,
            "move",
            "new parent",
            vec!["root".into(), "other".into()],
            0,
        );
        assert_eq!(key(&mut choice, KeyCode::Down), None);
        assert_eq!(key(&mut choice, KeyCode::Enter), Some(Answer::Choice(1)));
        assert_eq!(key(&mut choice, KeyCode::Esc), Some(Answer::Cancelled));
        let mut confirm = Prompt::confirm(owner, "delete", "delete subtree?");
        assert_eq!(key(&mut confirm, KeyCode::Char('q')), None);
        assert_eq!(
            key(&mut confirm, KeyCode::Char('n')),
            Some(Answer::Cancelled)
        );
        assert_eq!(key(&mut confirm, KeyCode::Enter), Some(Answer::Cancelled));
        assert_eq!(key(&mut confirm, KeyCode::Char('y')), Some(Answer::Yes));
        let mut line = Prompt::line(owner, "title", "title", "一é");
        key(&mut line, KeyCode::Left);
        key(&mut line, KeyCode::Delete);
        key(&mut line, KeyCode::Backspace);
        key(&mut line, KeyCode::Char('二'));
        assert_eq!(
            key(&mut line, KeyCode::Enter),
            Some(Answer::Text("二".into()))
        );
    }
}
