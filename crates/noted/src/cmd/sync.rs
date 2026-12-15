//! The sync commands: `clone`, `remote`, `login`, `sync`, `status`, `conflicts`.

// Stub of WP-00: WP-43 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Context, cli, not_implemented};

/// `noted clone URL [DIR]`: creates a local store from a server.
pub fn clone(ctx: &Context, args: &cli::CloneArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted remote set URL | show | remove`.
pub fn remote(ctx: &Context, args: &cli::RemoteArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted login`: reads a token without echo, or from stdin, and stores it.
pub fn login(ctx: &Context) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted sync [--dry-run]`: fails when it parked a conflict.
pub fn sync(ctx: &Context, args: &cli::SyncArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted status`.
pub fn status(ctx: &Context, args: &cli::StatusArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted conflicts [list | show ID | restore ID | drop ID]`.
pub fn conflicts(ctx: &Context, args: &cli::ConflictsArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}
