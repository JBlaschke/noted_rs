//! `noted serve`.

use noted_server::{
    ServeConfig, ServerConfig,
    config::{DEFAULT_BIND, resolve_path},
};
use std::path::PathBuf;

use crate::{Context, cli};

/// `noted serve`: builds the tokio runtime and runs `noted_server::serve`.
pub fn serve(ctx: &Context, args: &cli::ServeArgs) -> anyhow::Result<()> {
    let store = ctx.store()?;
    let env = std::env::var_os(noted_core::config::ENV_CONFIG).map(PathBuf::from);
    let path = resolve_path(args.config.as_deref(), env.as_deref(), store.dir());
    let config = ServerConfig::load(&path)?;
    let bind = args
        .bind
        .as_ref()
        .or(config.bind.as_ref())
        .map_or(DEFAULT_BIND, String::as_str)
        .into();
    let cfg = ServeConfig {
        store,
        bind,
        config,
        allow_hosts: args.allow_host.clone(),
        open_browser: args.browser,
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(noted_server::serve(cfg))
}
