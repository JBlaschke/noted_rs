//! `noted tui`, also what `noted` without a command runs.

// Stub of WP-00: WP-20 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Context, cli, not_implemented};

/// `noted tui`: opens the terminal UI.
pub fn tui(ctx: &Context, args: &cli::TuiArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}
