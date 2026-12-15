//! `noted serve`.

// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Context, cli, not_implemented};

/// `noted serve`: builds the tokio runtime and runs `noted_server::serve`.
pub fn serve(ctx: &Context, args: &cli::ServeArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}
