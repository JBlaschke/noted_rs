//! `noted archive`, and the archiving that `noted link --archive` shares with it.

// Stub of WP-00: WP-52 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Context, cli, not_implemented};

/// `noted archive REF [--url URL | --all]`.
pub fn archive(ctx: &Context, args: &cli::ArchiveArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// Archives one resource of an item (`noted_archive::archive_url`, then `ops::set_archive`)
/// and prints the result. `noted link --archive` calls it after it added the resource.
pub fn archive_resource(
    ctx: &Context,
    store: &noted_core::Store,
    item: &noted_core::ItemId,
    resource: &str,
) -> anyhow::Result<()> {
    Err(not_implemented())
}
