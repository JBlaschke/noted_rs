//! `noted tui`, also what `noted` without a command runs.

use crate::{Context, cli};
use noted_core::config::{self, LocalConfig, UserConfig};
use noted_tui::TuiOptions;

/// `noted tui`: opens the terminal UI.
pub fn tui(ctx: &Context, args: &cli::TuiArgs) -> anyhow::Result<()> {
    let store = ctx.store()?;
    let local = LocalConfig::load(store.dir())?;
    let opts = options(args, &local, &UserConfig::load()?);
    noted_tui::run(store, opts)
}

fn options(args: &cli::TuiArgs, local: &LocalConfig, user: &UserConfig) -> TuiOptions {
    TuiOptions {
        vim: config::resolve_vim(local, user),
        ascii: config::resolve_ascii(args.ascii, local, user),
        actor: config::actor(&local.device),
        no_auto_sync: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tui_vim_resolves_local_over_user_over_default() {
        let args = cli::TuiArgs { ascii: false };
        let mut local = LocalConfig::new("fixture");
        let mut user = UserConfig::default();
        assert!(options(&args, &local, &user).vim);
        user.ui.vim = Some(false);
        assert!(!options(&args, &local, &user).vim);
        local.ui.vim = Some(true);
        assert!(options(&args, &local, &user).vim);
        user.ui.vim = Some(true);
        local.ui.vim = Some(false);
        assert!(!options(&args, &local, &user).vim);
    }
}
