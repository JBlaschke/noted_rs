// Stub of WP-101a: WP-108c implements Editor and removes this attribute.
#![allow(unused_variables, dead_code)]
//! The pure core of the TUI editor (D34): a line buffer that keeps the loaded bytes and a grouped history.

pub mod buffer;
pub mod history;
pub mod motion;

pub mod highlight;
pub mod vim;
use buffer::{Buffer, Pos};
use crossterm::event::KeyEvent;
use motion::Range;
/// The active input mode.
#[derive(Debug, Clone, PartialEq, Eq, Copy, Hash)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
}
/// An editor command for the containing view.
#[derive(Debug, Clone, PartialEq, Eq, Copy, Hash)]
pub enum Command {
    Save,
    Quit,
    SaveQuit,
    ForceQuit,
    Draft,
    Preview,
    Leave,
}
/// The result of processing editor input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    None,
    Changed,
    Command(Command),
    Message(String),
}
/// A text buffer and its modal editing state.
#[derive(Debug, Clone)]
pub struct Editor {
    _private: (),
}
impl Editor {
    /// Starts an editor on the supplied text.
    pub fn new(text: &str, vim: bool) -> Editor {
        todo!()
    }
    /// Applies one key press with the last drawn page height.
    pub fn key(&mut self, key: KeyEvent, page: usize) -> Outcome {
        todo!()
    }
    /// Inserts a paste after normalizing its line breaks.
    pub fn paste(&mut self, text: &str) -> Outcome {
        todo!()
    }
    /// The editable text.
    pub fn buffer(&self) -> &Buffer {
        todo!()
    }
    /// The current cursor position.
    pub fn cursor(&self) -> Pos {
        todo!()
    }
    /// The current editor mode.
    pub fn mode(&self) -> Mode {
        todo!()
    }
    /// The mode and pending command for the status line.
    pub fn status(&self) -> String {
        todo!()
    }
    /// The command or search currently being typed.
    pub fn command_line(&self) -> Option<&str> {
        todo!()
    }
    /// The active selection, if any.
    pub fn selection(&self) -> Option<Range> {
        todo!()
    }
}
