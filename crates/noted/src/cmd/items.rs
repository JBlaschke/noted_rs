//! The item commands: `add`, `ls`, `tree`, `show`, `edit`, `mv`, `rm`, `link`.

// Stub of WP-00: WP-17 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::{Context, cli, not_implemented};

/// `noted add`: creates a note or a todo and prints its id.
pub fn add(ctx: &Context, args: &cli::AddArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted ls [REF]`: the children of an item, or the root items.
pub fn ls(ctx: &Context, args: &cli::ListArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted tree [REF]`: the tree below an item with the progress glyphs of §9.
pub fn tree(ctx: &Context, args: &cli::ListArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted show REF`: one item with its stages, body and resources.
pub fn show(ctx: &Context, args: &cli::ShowArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted edit REF`: opens the item file in the editor and validates it on exit.
pub fn edit(ctx: &Context, args: &cli::EditArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted mv REF …`: moves an item.
pub fn mv(ctx: &Context, args: &cli::MvArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted rm REF [-r]`: deletes an item.
pub fn rm(ctx: &Context, args: &cli::RmArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}

/// `noted link REF URL`: adds a resource; with `--archive` it then calls [`crate::cmd::archive::archive_resource`].
pub fn link(ctx: &Context, args: &cli::LinkArgs) -> anyhow::Result<()> {
    Err(not_implemented())
}
