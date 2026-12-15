//! `noted doctor`.

// Stub of WP-00: WP-17 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Context, cli, not_implemented};

/// `noted doctor [--fix]`: validates the store, rebuilds caches, reports lost items; fails when it found a problem.
pub fn doctor(ctx: &Context, args: &cli::DoctorArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}
