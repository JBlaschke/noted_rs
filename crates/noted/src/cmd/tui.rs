//! `noted tui`, also what `noted` without a command runs.

use crate::{Context, cli};
use noted_core::config::{self, LocalConfig, UserConfig};
use noted_tui::TuiOptions;

/// `noted tui`: opens the terminal UI.
pub fn tui(ctx: &Context, args: &cli::TuiArgs) -> anyhow::Result<()> {
    let store = ctx.store()?;
    let local = LocalConfig::load(store.dir())?;
    let opts = TuiOptions {
        // v1.1 adapter: WP-111c replaces this body.
        vim: false,
        ascii: config::resolve_ascii(args.ascii, &local, &UserConfig::load()?),
        actor: config::actor(&local.device),
        no_auto_sync: false,
    };
    noted_tui::run(store, opts)
}
