//! The sync commands: `clone`, `remote`, `login`, `sync`, `status`, `conflicts`.

use std::io::{self, IsTerminal};
use std::path::Path;

use anyhow::{bail, ensure};
use noted_core::Store;
use noted_core::config::{self, LocalConfig, RemoteConfig};
use noted_server::config::lock_config;
use noted_sync::{HttpRemote, Remote, SyncError, SyncOptions, state::save_token};

use crate::{Context, cli, json};

fn token(prompt: &str) -> anyhow::Result<String> {
    if io::stdin().is_terminal() {
        Ok(rpassword::prompt_password(prompt)?)
    } else {
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        Ok(line.trim_end_matches(['\r', '\n']).to_owned())
    }
}

/// Creates a local store and binds its credential after publication.
pub fn clone(ctx: &Context, args: &cli::CloneArgs) -> anyhow::Result<()> {
    let input = token("API token (leave blank for no authentication): ")?;
    let token = (!input.is_empty()).then_some(input.as_str());
    let remote = HttpRemote::new(&args.url, token)?;
    let dir = match args.dir.as_ref().or(ctx.global.store.as_ref()) {
        Some(dir) => dir.clone(),
        None => {
            let name = remote.info()?.name;
            ensure!(
                Path::new(&name).file_name() == Some(name.as_ref())
                    && !name.contains(['/', '\\', ':'])
                    && !name.chars().any(char::is_control),
                "unsafe store name; specify a clone directory"
            );
            name.into()
        }
    };
    let store = noted_sync::clone_store(&remote, &dir, &config::default_device())?;
    if let Some(token) = token {
        bind_token(&store, remote.url(), token)?;
    }
    Ok(())
}

/// Shows or changes the configured remote.
pub fn remote(ctx: &Context, args: &cli::RemoteArgs) -> anyhow::Result<()> {
    use cli::RemoteCommand::*;
    let store = ctx.store()?;
    let new_remote = match &args.command {
        Show => {
            println!("{}", noted_sync::open_remote(&store)?.url());
            return Ok(());
        }
        Set { url } => Some(HttpRemote::new(url, None)?),
        Remove => None,
    };
    let _lock = lock_config(&store.state_dir().join("local.toml"))?;
    let mut local = LocalConfig::load(store.dir())?;
    match new_remote {
        None => {
            save_token(&store, None)?;
            local.remote = None;
            local.save(store.dir())?;
        }
        Some(remote) => {
            let previous = local
                .remote
                .as_ref()
                .and_then(|r| HttpRemote::new(&r.url, None).ok());
            if previous.as_ref().map(Remote::url) != Some(remote.url()) {
                save_token(&store, None)?;
            }
            let prefs = local.remote.get_or_insert_with(|| RemoteConfig {
                url: String::new(),
                auto_sync: true,
                interval: noted_core::limits::AUTO_SYNC_INTERVAL,
                blobs: Default::default(),
            });
            prefs.url = remote.url().into();
            local.save(store.dir())?;
        }
    }
    Ok(())
}

/// Reads a token without echo, or from stdin, and binds it to the remote.
pub fn login(ctx: &Context) -> anyhow::Result<()> {
    let store = ctx.store()?;
    let url = LocalConfig::load(store.dir())?
        .remote
        .ok_or(SyncError::NoRemote)?
        .url;
    let input = token("API token: ")?;
    ensure!(!input.is_empty(), "no token supplied");
    let remote = HttpRemote::new(&url, Some(&input))?;
    bind_token(&store, remote.url(), &input)
}

fn bind_token(store: &Store, url: &str, token: &str) -> anyhow::Result<()> {
    let _lock = lock_config(&store.state_dir().join("local.toml"))?;
    let current = LocalConfig::load(store.dir())?
        .remote
        .ok_or(SyncError::NoRemote)?;
    ensure!(
        HttpRemote::new(&current.url, None)?.url() == url,
        "remote changed; run noted login again"
    );
    Ok(save_token(store, Some(token))?)
}

/// Pulls, merges and pushes local edits, or previews those operations.
pub fn sync(ctx: &Context, args: &cli::SyncArgs) -> anyhow::Result<()> {
    let store = if args.dry_run {
        Store::open_for_preview(&ctx.store_dir()?)?
    } else {
        ctx.store()?
    };
    let remote = noted_sync::open_remote(&store)?;
    let local = LocalConfig::load(store.dir())?;
    let report = noted_sync::sync(
        &store,
        &remote,
        &SyncOptions {
            dry_run: args.dry_run,
            actor: config::actor(&local.device),
            blobs: local.remote.ok_or(SyncError::NoRemote)?.blobs,
        },
    )?;
    if args.dry_run {
        println!("dry run");
    }
    for action in &report.actions {
        println!("{:?} {}", action.kind, action.path);
    }
    for path in &report.recovery {
        println!("recovery copy: {}", path.display());
    }
    println!(
        "{} pulled, {} pushed, {} merged, {} pending",
        report.pulled,
        report.pushed,
        report.merged,
        report.pending.len()
    );
    if !report.dry_run
        && let Some(parked) = report.parked.first()
    {
        bail!(
            "{} conflict(s) parked; inspect with `noted conflicts show {}`",
            report.parked.len(),
            parked.id
        );
    }
    Ok(())
}

/// Shows local sync state without contacting the server.
pub fn status(ctx: &Context, args: &cli::StatusArgs) -> anyhow::Result<()> {
    let state = noted_sync::status(&ctx.store()?)?;
    if args.json {
        return json(&state);
    }
    println!("remote: {}", state.remote.as_deref().unwrap_or("none"));
    println!(
        "last sync: {} (sequence {})",
        state
            .last_sync
            .map(|at| at.to_string())
            .unwrap_or_else(|| "never".into()),
        state.last_seq
    );
    println!(
        "{} pending, {} parked",
        state.pending.len(),
        state.parked.len()
    );
    for path in state.pending {
        println!("{path}");
    }
    Ok(())
}

/// Inspects and resolves locally parked versions.
pub fn conflicts(ctx: &Context, args: &cli::ConflictsArgs) -> anyhow::Result<()> {
    use cli::ConflictsCommand::*;
    let store = ctx.store()?;
    match args.command.as_ref().unwrap_or(&List { json: false }) {
        List { json: machine } => {
            let list = noted_sync::conflicts(&store)?;
            if *machine {
                return json(&list);
            }
            for parked in list {
                println!("{} {} {}", parked.id, parked.path, parked.at);
            }
        }
        Show { id } => {
            let content = noted_sync::read_conflict(&store, id)?;
            println!(
                "{}\n--- local\n{}\n--- remote\n{}",
                content.meta.path,
                String::from_utf8_lossy(&content.local),
                String::from_utf8_lossy(&content.remote)
            );
        }
        Restore { id } => {
            noted_sync::restore_conflict(&store, id, &ctx.actor(&store)?)?;
        }
        Drop { id } => noted_sync::drop_conflict(&store, id)?,
    }
    Ok(())
}
