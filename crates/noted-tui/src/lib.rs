//! The terminal UI of `noted` (`docs/DESIGN.md` §5.6 and §9).
//!
//! The state changes only in the pure [`update`]; everything that touches the store, the
//! terminal or the network is an [`Effect`] that the event loop carries out.

#![forbid(unsafe_code)]

pub mod app;
pub mod editor;
pub mod keymap;
pub mod term;
pub mod theme;
pub mod worker;

/// The views of §9. Each module owns its part of the [`State`], a `handle` and a `draw`.
pub mod views {
    pub mod board;
    pub mod editor;
    pub mod help;
    pub mod item;
    pub mod search;
    pub mod sync;
    pub mod todos;
    pub mod tree;
    pub mod workflows;
}

/// Widgets that several views use.
pub mod widgets {
    pub(crate) mod archive;
    pub mod command;
    pub mod editor;
    pub mod graph;
    pub mod markdown;
    pub mod panel;
    pub mod progress;
    pub mod prompt;
}

pub use app::{Effect, Msg, State, TuiOptions, ViewId, run, update, view};
