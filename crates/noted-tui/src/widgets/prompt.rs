//! The modal prompts: a one-line text field, a yes/no question and single- or multiple-choice lists.

use super::panel::Panel;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::app::ViewId;
use crate::keymap::{self, Binding};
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
    filter: String,
    bindings: Vec<&'static Binding>,
    /// Whether a text field of the owner takes printable keys: a command then runs by a named key.
    typing: bool,
    /// Whether the field takes an address: a paste then drops line breaks and tabs, as a browser's
    /// address field does, instead of turning them into spaces.
    address: bool,
}

/// The kinds of prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptKind {
    /// A set of choices.
    Pick {
        options: Vec<String>,
        picked: Vec<bool>,
        selected: usize,
    },
    /// A one-line text field. `Enter` answers `Answer::Text`.
    Line {
        /// The text so far.
        text: String,
        /// The cursor as a character index into `text`.
        cursor: usize,
    },
    /// A question. Only `y`/`Y` confirms; Enter and `n` cancel.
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
    /// Chosen indexes of a pick list.
    Picked(Vec<usize>),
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
    /// Opens a multiple-choice prompt.
    pub fn pick(
        owner: ViewId,
        tag: &'static str,
        title: &str,
        options: Vec<String>,
        mut picked: Vec<bool>,
    ) -> Prompt {
        picked.resize(options.len(), false);
        Prompt {
            owner,
            tag,
            title: title.into(),
            kind: PromptKind::Pick {
                options,
                picked,
                selected: 0,
            },
            filter: String::new(),
            bindings: vec![],
            typing: false,
            address: false,
        }
    }

    /// A choice composer whose right column shows the keys each action accepts.
    pub fn commands(state: &crate::State) -> Self {
        let mut prompt = Self::choice(state.view, "palette", "Commands", vec![], 0);
        prompt.refresh_commands(state);
        prompt
    }

    /// Refresh the command rows, keeping the filter and any still-matching selected binding.
    pub(crate) fn refresh_commands(&mut self, state: &crate::State) {
        let bindings = crate::app::available(state);
        let typing = crate::views::items::typing(state);
        if self.owner == state.view && self.bindings == bindings && self.typing == typing {
            return;
        }
        let PromptKind::Choice { options, selected } = &mut self.kind else {
            return;
        };
        // `selected` is a row in the filtered list; a reply can insert or remove earlier rows.
        let chosen = matching(options, &self.filter, self.typing, &self.bindings)
            .get(*selected)
            .and_then(|&i| self.bindings.get(i))
            .copied();
        *options = bindings.iter().map(|b| b.help.to_owned()).collect();
        *selected = chosen
            .and_then(|binding| {
                matching(options, &self.filter, typing, &bindings)
                    .into_iter()
                    .position(|i| bindings[i] == binding)
            })
            .unwrap_or(0);
        self.owner = state.view;
        self.bindings = bindings;
        self.typing = typing;
    }

    pub(crate) fn chosen_key(&self, answer: &Answer) -> Option<KeyEvent> {
        let Answer::Choice(index) = answer else {
            return None;
        };
        let keys = command_keys(self.typing, &self.bindings, *index)?;
        keymap::press(keys.split_whitespace().next()?)
    }

    /// Marks a text prompt as taking an address: a paste drops CR, LF and TAB.
    pub(crate) fn for_address(mut self) -> Prompt {
        self.address = true;
        self
    }

    /// Insert a paste atomically; line breaks become spaces in single-line fields, and are
    /// dropped in an address field.
    pub fn paste(&mut self, text: &str) {
        let text = if self.address {
            text.replace(['\r', '\n', '\t'], "")
        } else {
            text.replace("\r\n", " ").replace(['\r', '\n', '\t'], " ")
        };
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        match &mut self.kind {
            PromptKind::Line {
                text: value,
                cursor,
            } => {
                let at = value
                    .char_indices()
                    .nth(*cursor)
                    .map_or(value.len(), |(i, _)| i);
                value.insert_str(at, &text);
                *cursor += text.chars().count();
            }
            PromptKind::Choice { selected, .. } | PromptKind::Pick { selected, .. } => {
                self.filter.push_str(&text);
                *selected = 0;
            }
            PromptKind::Confirm => (),
        }
    }

    pub(crate) fn height(&self) -> u16 {
        let choices = match &self.kind {
            PromptKind::Choice { options, .. } | PromptKind::Pick { options, .. } => {
                matching(options, &self.filter, self.typing, &self.bindings)
                    .len()
                    .max(if self.tag == "palette" { 3 } else { 1 })
            }
            _ => 0,
        };
        u16::try_from(choices + 3).unwrap_or(u16::MAX)
    }

    /// A text prompt that starts with `initial`, the cursor at its end.
    pub fn line(owner: ViewId, tag: &'static str, title: &str, initial: &str) -> Prompt {
        Prompt {
            filter: String::new(),
            bindings: vec![],
            typing: false,
            address: false,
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
            filter: String::new(),
            bindings: vec![],
            typing: false,
            address: false,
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
            filter: String::new(),
            bindings: vec![],
            typing: false,
            address: false,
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
    let is_pick = matches!(prompt.kind, PromptKind::Pick { .. });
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
        PromptKind::Pick { picked, .. } if key.code == KeyCode::Enter => {
            return Some(Answer::Picked(
                picked
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &mark)| mark.then_some(i))
                    .collect(),
            ));
        }
        PromptKind::Pick {
            options,
            selected,
            picked,
        } if key.code == KeyCode::Char(' ') => {
            let visible = matching(options, &prompt.filter, prompt.typing, &prompt.bindings);
            let index = *visible.get(*selected)?;
            let mark = picked.get_mut(index)?;
            *mark = !*mark;
        }
        PromptKind::Choice { options, selected }
        | PromptKind::Pick {
            options, selected, ..
        } => {
            let visible = matching(options, &prompt.filter, prompt.typing, &prompt.bindings);
            let last = visible.len().saturating_sub(1);
            match key.code {
                KeyCode::Char('k')
                    if prompt.tag != "palette" && !is_pick && prompt.filter.is_empty() =>
                {
                    *selected = selected.saturating_sub(1)
                }
                KeyCode::Up => *selected = selected.saturating_sub(1),
                KeyCode::Char('j')
                    if prompt.tag != "palette" && !is_pick && prompt.filter.is_empty() =>
                {
                    *selected = selected.saturating_add(1).min(last)
                }
                KeyCode::Down => *selected = selected.saturating_add(1).min(last),
                KeyCode::Home => *selected = 0,
                KeyCode::End => *selected = last,
                KeyCode::Backspace if prompt.filter.is_empty() && prompt.tag == "palette" => {
                    return Some(Answer::Cancelled);
                }
                KeyCode::Backspace => {
                    prompt.filter.pop();
                    *selected = 0;
                }
                KeyCode::Char(c) if !c.is_control() => {
                    prompt.filter.push(c);
                    *selected = 0;
                }
                KeyCode::Enter => {
                    return visible.get(*selected).copied().map(Answer::Choice);
                }
                _ => (),
            }
        }
    }
    None
}

fn command_keys(typing: bool, bindings: &[&Binding], index: usize) -> Option<&'static str> {
    keymap::keys_of(bindings.get(index)?, typing)
}

fn matching(options: &[String], filter: &str, typing: bool, bindings: &[&Binding]) -> Vec<usize> {
    let needle = filter.to_lowercase();
    options
        .iter()
        .enumerate()
        .filter(|(i, option)| {
            let text = option.to_lowercase();
            let Some(keys) = command_keys(typing, bindings, *i) else {
                return text.contains(&needle);
            };
            needle.split_whitespace().all(|word| {
                text.contains(word)
                    || keys
                        .split_whitespace()
                        .any(|key| key.eq_ignore_ascii_case(word))
            })
        })
        .map(|(i, _)| i)
        .collect()
}

// With fewer than six rows the borders would take room needed for the choices and input.
const PANEL_HEIGHT: u16 = 6;

fn command_content(area: Rect) -> Rect {
    if area.height >= PANEL_HEIGHT {
        Panel::inner(area)
    } else {
        let heading = u16::from(area.height >= 3);
        Rect::new(area.x, area.y + heading, area.width, area.height - heading)
    }
}

/// Whether the command list can show the selection mark and label above the filter.
pub(crate) fn can_run_command(area: Rect) -> bool {
    let content = command_content(area);
    content.height >= 2 && content.width >= 3
}

/// Draw the docked composer, keeping its cursor and selection visible.
pub fn draw(prompt: &Prompt, theme: &Theme, frame: &mut Frame, area: Rect) {
    let commands = prompt.tag == "palette";
    let visible = match &prompt.kind {
        PromptKind::Choice { options, .. } | PromptKind::Pick { options, .. } => {
            matching(options, &prompt.filter, prompt.typing, &prompt.bindings)
        }
        _ => vec![],
    };
    let count = commands.then(|| format!("{} of {}", visible.len(), prompt.bindings.len()));

    let keys = if commands {
        if theme.ascii {
            "enter run | up/down choose | esc close"
        } else {
            "enter run · ↑/↓ choose · esc close"
        }
    } else if matches!(prompt.kind, PromptKind::Confirm) {
        if theme.ascii {
            "y yes | enter/n no | esc cancel"
        } else {
            "y yes · enter/n no · esc cancel"
        }
    } else if theme.ascii {
        "enter accept | esc cancel"
    } else {
        "enter accept · esc cancel"
    };
    let inner = if commands && area.height < PANEL_HEIGHT {
        if area.height >= 3 {
            frame.render_widget(theme.heading(&prompt.title, count, true), area);
        }
        command_content(area)
    } else {
        let mut panel = Panel::new(&prompt.title, count, true);
        panel.bottom = Some(Line::styled(keys, theme.dim()).right_aligned());
        panel.draw(theme, frame, area)
    };
    if inner.is_empty() {
        return;
    }
    let count = usize::from(inner.height.saturating_sub(1));
    let (text, cursor) = match &prompt.kind {
        PromptKind::Confirm => ("[y] yes   [n/Enter] no", None),
        PromptKind::Line { text, cursor } => (text.as_str(), Some(*cursor)),
        PromptKind::Choice { options, selected }
        | PromptKind::Pick {
            options, selected, ..
        } => {
            if visible.is_empty() && count > 0 {
                frame.render_widget(
                    Line::styled(
                        if commands {
                            "no command matches"
                        } else {
                            "no matches"
                        },
                        theme.dim(),
                    ),
                    inner,
                );
            }
            let start = (selected + 1).saturating_sub(count);
            for (y, &i) in visible.iter().skip(start).take(count).enumerate() {
                let row = Rect::new(inner.x, inner.y + y as u16, inner.width, 1);
                // On narrow screens keep space for the mark and the action name before aliases.
                let key = command_keys(prompt.typing, &prompt.bindings, i)
                    .filter(|key| {
                        usize::from(row.width) >= 3 + options[i].width().min(8) + key.width()
                    })
                    .unwrap_or("");
                let mut text = Line::default();
                if let PromptKind::Pick { picked, .. } = &prompt.kind {
                    text.push_span(if picked.get(i) == Some(&true) {
                        "[x] "
                    } else {
                        "[ ] "
                    });
                }
                text.push_span(options[i].as_str());
                let line = theme.row(start + y == *selected, text);
                frame.render_widget(
                    line,
                    Rect {
                        width: row.width.saturating_sub(if key.is_empty() {
                            0
                        } else {
                            key.len() as u16 + 1
                        }),
                        ..row
                    },
                );
                frame.render_widget(Line::styled(key, theme.dim()).right_aligned(), row);
            }
            (prompt.filter.as_str(), Some(prompt.filter.chars().count()))
        }
    };
    let row = Rect::new(inner.x, inner.bottom() - 1, inner.width, 1);
    frame.render_widget(
        if commands {
            Line::from(": ")
        } else {
            Line::from(theme.mark(true))
        },
        row,
    );
    let input = Rect::new(row.x + 2, row.y, row.width.saturating_sub(2), 1);
    if input.is_empty() {
        return;
    }
    let column =
        cursor.map(|n| text[..text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)].width());
    let scroll = column
        .unwrap_or(0)
        .saturating_sub(usize::from(input.width - 1));
    frame.render_widget(
        Paragraph::new(text).scroll((0, u16::try_from(scroll).unwrap_or(u16::MAX))),
        input,
    );
    if let Some(col) = column {
        frame.set_cursor_position((input.x + (col - scroll) as u16, input.y));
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
        let owner = ViewId::Items;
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

    #[test]
    fn a_paste_drops_line_breaks_in_an_address_prompt_and_spaces_them_elsewhere() {
        let paste = "a\nb\r\nc\td\re";
        let mut plain = Prompt::line(ViewId::Items, "title", "title", "");
        plain.paste(paste);
        let mut address = Prompt::line(ViewId::Items, "link_url", "address", "").for_address();
        address.paste(paste);
        let text = |p: &Prompt| match &p.kind {
            PromptKind::Line { text, cursor } => (text.clone(), *cursor),
            other => panic!("{other:?}"),
        };
        assert_eq!(text(&plain), ("a b c d e".into(), 9));
        assert_eq!(text(&address), ("abcde".into(), 5));
    }

    #[test]
    fn pick_retains_filtered_selections_in_original_order() {
        let mut prompt = Prompt::pick(
            ViewId::Item,
            "needs",
            "needs",
            vec!["Alpha".into(), "Beta".into(), "Kappa".into()],
            vec![false, true],
        );
        key(&mut prompt, KeyCode::Char('k'));
        key(&mut prompt, KeyCode::Char(' '));
        key(&mut prompt, KeyCode::Backspace);
        prompt.paste("ALP");
        key(&mut prompt, KeyCode::Char(' '));
        prompt.paste("missing");
        key(&mut prompt, KeyCode::Char(' '));
        assert_eq!(
            key(&mut prompt, KeyCode::Enter),
            Some(Answer::Picked(vec![0, 1, 2]))
        );
    }
}
