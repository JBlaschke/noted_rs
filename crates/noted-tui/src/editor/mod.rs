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
#[derive(Debug, Clone, PartialEq, Eq, Copy, Hash)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
}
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    None,
    Changed,
    Command(Command),
    Message(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {}
impl Editor {
    pub fn new(text: &str, vim: bool) -> Editor {
        todo!()
    }
    pub fn key(&mut self, key: KeyEvent, page: usize) -> Outcome {
        todo!()
    }
    pub fn paste(&mut self, text: &str) -> Outcome {
        todo!()
    }
    pub fn buffer(&self) -> &Buffer {
        todo!()
    }
    pub fn cursor(&self) -> Pos {
        todo!()
    }
    pub fn mode(&self) -> Mode {
        todo!()
    }
    pub fn status(&self) -> String {
        todo!()
    }
    pub fn command_line(&self) -> Option<&str> {
        todo!()
    }
    pub fn selection(&self) -> Option<Range> {
        todo!()
    }
}
