//! `noted server`: `hash-password`, `token create`, `token revoke`.

// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Context, cli, not_implemented};

/// `noted server …`.
pub fn server(ctx: &Context, args: &cli::ServerArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}
