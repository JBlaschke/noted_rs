//! `noted server`: `hash-password`, `token create`, `token revoke`.

use anyhow::{Context as _, ensure};
use noted_server::{
    ServerConfig, auth,
    config::{TokenEntry, resolve_path},
};
use std::io::{self, IsTerminal};
use std::path::PathBuf;

use crate::{Context, cli};

/// `noted server …`.
pub fn server(ctx: &Context, args: &cli::ServerArgs) -> anyhow::Result<()> {
    match &args.command {
        cli::ServerCommand::HashPassword => {
            let password = if io::stdin().is_terminal() {
                rpassword::prompt_password("Password: ")?
            } else {
                let mut line = String::new();
                io::stdin().read_line(&mut line)?;
                line.trim_end_matches(['\r', '\n']).to_owned()
            };
            ensure!(!password.is_empty(), "password must not be empty");
            println!("{}", auth::hash_password(&password)?);
        }
        cli::ServerCommand::Token { command } => {
            let env = std::env::var_os(noted_core::config::ENV_CONFIG).map(PathBuf::from);
            let path = match args.config.as_ref().or(env.as_ref()) {
                Some(path) => path.clone(),
                None => resolve_path(None, None, &ctx.store_dir()?),
            };
            let _lock = noted_server::config::lock_config(&path)
                .with_context(|| format!("cannot lock configuration {}", path.display()))?;
            let mut config = ServerConfig::load(&path)?;
            match command {
                cli::TokenCommand::Create { name } => {
                    ensure!(
                        !config.tokens.iter().any(|t| &t.name == name),
                        "token name already exists"
                    );
                    let (raw, sha256) = auth::new_token();
                    config.tokens.push(TokenEntry {
                        name: name.clone(),
                        sha256,
                    });
                    config.save(&path)?;
                    println!("{raw}");
                }
                cli::TokenCommand::Revoke { name } => {
                    let before = config.tokens.len();
                    config.tokens.retain(|t| &t.name != name);
                    ensure!(config.tokens.len() < before, "unknown token name");
                    config.save(&path)?;
                }
            }
        }
    }
    Ok(())
}
