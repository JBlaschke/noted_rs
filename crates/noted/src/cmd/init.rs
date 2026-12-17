//! `noted init`.

use crate::{Context, cli};
use noted_core::{Store, ops};

/// `noted init [DIR] [--name NAME]`: creates a store.
pub fn init(ctx: &Context, args: &cli::InitArgs) -> anyhow::Result<()> {
    finish(ctx, &create(ctx, args)?)
}

/// Creates the schema 1 store in the requested directory.
pub fn create(ctx: &Context, args: &cli::InitArgs) -> anyhow::Result<Store> {
    let cwd = std::env::current_dir()?;
    let dir = args
        .dir
        .as_ref()
        .or(ctx.global.store.as_ref())
        .map(|p| cwd.join(p))
        .unwrap_or(cwd);
    let name = args
        .name
        .as_deref()
        .or_else(|| dir.file_name()?.to_str())
        .unwrap_or("notes");
    Ok(Store::init(&dir, name)?)
}

/// Installs the default label definitions and columns on the new handle.
pub fn finish(ctx: &Context, store: &Store) -> anyhow::Result<()> {
    let (_, hash) = ops::load_config(store)?;
    ops::board_init(store, &hash, &ctx.actor(store)?)?;
    Ok(())
}
