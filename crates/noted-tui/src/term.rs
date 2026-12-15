//! The terminal: raw mode and the alternate screen, their restoration on exit, panic and
//! Ctrl-C, suspending for an editor, and the clipboard.

// Stub of WP-00: WP-20 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::io;
use std::path::Path;

/// The terminal in TUI mode. Dropping it restores the terminal.
#[derive(Debug)]
pub struct Term {
    _private: (),
}

impl Term {
    /// Enters raw mode and the alternate screen and installs the panic hook.
    pub fn enter() -> io::Result<Term> {
        todo!()
    }

    /// Leaves TUI mode for a while (to run an editor).
    pub fn suspend(&mut self) -> io::Result<()> {
        todo!()
    }

    /// Enters TUI mode again after [`Term::suspend`].
    pub fn resume(&mut self) -> io::Result<()> {
        todo!()
    }
}

/// Whether the terminal is in TUI mode now. Tests use it to see that a panic restored it.
pub fn is_active() -> bool {
    todo!()
}

/// Restores the terminal if it is in TUI mode. Safe to call twice; the panic hook calls it.
pub fn restore() {
    todo!()
}

/// The escape sequence that puts `text` on the clipboard (OSC 52).
pub fn osc52(text: &str) -> String {
    todo!()
}

/// The editor command: `$VISUAL`, else `$EDITOR`, else `vi`, split at spaces.
pub fn editor_command(visual: Option<&str>, editor: Option<&str>) -> Vec<String> {
    todo!()
}

/// Runs the editor on a file and waits for it. The caller has suspended the terminal.
pub fn run_editor(path: &Path) -> io::Result<()> {
    todo!()
}
