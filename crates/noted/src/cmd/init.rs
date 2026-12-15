//! `noted init`.

// Stub of WP-00: WP-17 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Context, cli, not_implemented};

/// `noted init [DIR] [--name NAME]`: creates a store.
pub fn init(ctx: &Context, args: &cli::InitArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}
