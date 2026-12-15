//! The modal prompts: a one-line text field, a yes/no question and a choice from a list.

// Stub of WP-00: WP-20 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crossterm::event::KeyEvent;
use ratatui::Frame;
use ratatui::layout::Rect;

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
    todo!()
}

/// Draws the prompt over the lower part of `area`.
pub fn draw(prompt: &Prompt, theme: &Theme, frame: &mut Frame, area: Rect) {
    todo!()
}
