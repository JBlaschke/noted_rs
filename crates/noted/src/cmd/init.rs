//! `noted init`.

use crate::{Context, cli};

/// `noted init [DIR] [--name NAME]`: creates a store.
pub fn init(ctx: &Context, args: &cli::InitArgs) -> anyhow::Result<()> {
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
    noted_core::Store::init(&dir, name)?;
    Ok(())
}
