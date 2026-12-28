//! The `noted` binary: parses the command line of `docs/DESIGN.md` §6 and runs the command.
//!
//! Exit codes: 0 success, 1 runtime error, 2 usage error (clap).

#![forbid(unsafe_code)]

mod cli;

/// The commands, one module per group and owner.
mod cmd {
    pub mod archive;
    pub mod board;
    pub mod doctor;
    pub mod init;
    pub mod items;
    pub mod label;
    pub mod repo;
    pub mod serve;
    pub mod server_admin;
    pub mod sync;
    pub mod todo;
    pub mod tui;
    pub mod workflow;
}

use std::path::PathBuf;
use std::process::ExitCode;
use std::{cell::OnceCell, fmt};

use noted_core::config::{self, LocalConfig, UserConfig};
use noted_core::{Index, Store};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::registry::LookupSpan;

use crate::cli::{Cli, Command, Global};

/// What every command gets: the global flags and the way to the store.
#[derive(Debug, Clone)]
pub struct Context {
    global: Invocation,
}

/// The parsed flags and optional schema observation for this invocation.
#[derive(Debug, Clone, Default)]
struct Invocation {
    flags: Global,
    observation: Option<OnceCell<(Store, Option<u32>)>>,
}

impl std::ops::Deref for Invocation {
    type Target = Global;

    fn deref(&self) -> &Global {
        &self.flags
    }
}

impl Invocation {
    fn observe(&self, store: &Store) {
        if let Some(cell) = &self.observation {
            cell.get_or_init(|| (store.clone(), store.config().ok().map(|c| c.schema)));
        }
    }

    /// The notices for a schema that rose in this command: 2's first, then 3's.
    fn schema_notices(&self) -> Vec<&'static str> {
        let Some((store, Some(before))) = self.observation.as_ref().and_then(|cell| cell.get())
        else {
            return Vec::new();
        };
        let Some(after) = store.config().ok().map(|c| c.schema) else {
            return Vec::new();
        };
        let mut notices = Vec::new();
        if *before == 1 && after >= 2 {
            notices.push("noted: the store is now schema 2; noted 1.1 can no longer open it");
        }
        if *before <= 2 && after >= 3 {
            notices.push(
                "noted: the store is now schema 3; versions of noted before this one can no longer open it",
            );
        }
        notices
    }
}

impl Context {
    /// The store directory by the rules of §4.5: `--store`, `NOTED_STORE`, the nearest
    /// ancestor of the current directory with a `noted.toml`, `default_store`.
    pub fn store_dir(&self) -> anyhow::Result<PathBuf> {
        let env = std::env::var_os(config::ENV_STORE).map(PathBuf::from);
        let cwd = std::env::current_dir()?;
        let user = UserConfig::load()?;
        let dir =
            config::discover_store(self.global.store.as_deref(), env.as_deref(), &cwd, &user)?;
        Ok(dir)
    }

    /// Opens the store.
    pub fn store(&self) -> anyhow::Result<Store> {
        let store = Store::open(&self.store_dir()?)?;
        self.global.observe(&store);
        Ok(store)
    }

    /// Opens the store and builds its index.
    pub fn store_and_index(&self) -> anyhow::Result<(Store, Index)> {
        let store = self.store()?;
        let index = Index::build(&store)?;
        Ok((store, index))
    }

    /// The actor name of changes made by this process: `<OS user>@<device>`.
    pub fn actor(&self, store: &Store) -> anyhow::Result<String> {
        let local = LocalConfig::load(store.dir())?;
        Ok(config::actor(&local.device))
    }
}

fn ascii(store: &Store) -> anyhow::Result<bool> {
    Ok(config::resolve_ascii(
        false,
        &LocalConfig::load(store.dir())?,
        &UserConfig::load()?,
    ))
}

fn resolve(index: &Index, reference: &str) -> anyhow::Result<noted_core::ItemId> {
    match index.resolve(reference) {
        Err(noted_core::RefError::Ambiguous { candidates, .. }) => anyhow::bail!(
            "ambiguous reference {reference:?}: {}",
            candidates
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        result => Ok(result?),
    }
}

fn json(value: &impl serde::Serialize) -> anyhow::Result<()> {
    println!("{}", serde_json::to_string(value)?);
    Ok(())
}

fn edit_draft(
    store: &Store,
    bytes: &[u8],
    filename: &str,
    mut save: impl FnMut(&[u8]) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    use noted_core::limits::MAX_DOC_BYTES;
    use std::io::{Read, Write};
    let dir = noted_tui::term::draft_directory(store)?;
    let path = dir.path().join(filename);
    std::fs::write(&path, bytes)?;
    loop {
        noted_tui::term::run_editor(&path)?;
        let mut draft = Vec::new();
        std::fs::File::open(&path)?
            .take(MAX_DOC_BYTES + 1)
            .read_to_end(&mut draft)?;
        let result = if draft.len() as u64 > MAX_DOC_BYTES {
            Err(anyhow::anyhow!("document exceeds {MAX_DOC_BYTES} bytes"))
        } else {
            save(&draft)
        };
        let Err(error) = result else { return Ok(()) };
        if error
            .downcast_ref::<noted_core::ops::OpError>()
            .is_some_and(|e| e.is_stale())
        {
            return Err(noted_tui::term::retain_draft(dir, &path, error));
        }
        eprint!("noted: error: {error}\nreopen draft? [y/N] ");
        std::io::stderr().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Err(error);
        }
    }
}

/// The error of a command that no work package has implemented yet.
pub fn not_implemented() -> anyhow::Error {
    anyhow::anyhow!("not implemented")
}

fn main() -> ExitCode {
    let cli = Cli::try_parse_from(std::env::args_os()).unwrap_or_else(|e| e.exit());
    init_logging(&cli.global);
    let observe = !matches!(
        cli.command,
        None | Some(
            Command::Tui(_)
                | Command::Serve(_)
                | Command::Server(_)
                | Command::Clone(_)
                | Command::Sync(cli::SyncArgs { dry_run: true })
        )
    );
    let ctx = Context {
        global: Invocation {
            flags: cli.global,
            observation: observe.then(OnceCell::new),
        },
    };
    let result = run(&ctx, cli.command);
    finish(&ctx, result, |line| eprintln!("{line}"))
}

fn finish(ctx: &Context, result: anyhow::Result<()>, mut stderr: impl FnMut(String)) -> ExitCode {
    for notice in ctx.global.schema_notices() {
        stderr(notice.into());
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            stderr(format!("noted: error: {err:#}"));
            ExitCode::from(1)
        }
    }
}

fn run(ctx: &Context, command: Option<Command>) -> anyhow::Result<()> {
    let Some(command) = command else {
        return cmd::tui::tui(ctx, &cli::TuiArgs::default());
    };
    match command {
        Command::Init(args) if ctx.global.observation.is_some() => {
            let store = cmd::init::create(ctx, &args)?;
            ctx.global.observe(&store);
            cmd::init::finish(ctx, &store)
        }
        Command::Init(args) => cmd::init::init(ctx, &args),
        Command::Clone(args) => cmd::sync::clone(ctx, &args),
        Command::Remote(args) => cmd::sync::remote(ctx, &args),
        Command::Login => cmd::sync::login(ctx),
        Command::Sync(args) => cmd::sync::sync(ctx, &args),
        Command::Status(args) => cmd::sync::status(ctx, &args),
        Command::Conflicts(args) => cmd::sync::conflicts(ctx, &args),
        Command::Tui(args) => cmd::tui::tui(ctx, &args),
        Command::Serve(args) => cmd::serve::serve(ctx, &args),
        Command::Add(args) => cmd::items::add(ctx, &args),
        Command::Ls(args) => cmd::items::ls(ctx, &args),
        Command::Tree(args) => cmd::items::tree(ctx, &args),
        Command::Show(args) => cmd::items::show(ctx, &args),
        Command::Edit(args) => cmd::items::edit(ctx, &args),
        Command::Mv(args) => cmd::items::mv(ctx, &args),
        Command::Rm(args) => cmd::items::rm(ctx, &args),
        Command::Todo(args) => cmd::todo::todo(ctx, &args),
        Command::Label(args) => cmd::label::label(ctx, &args),
        Command::Board(args) => cmd::board::board(ctx, &args),
        Command::Link(args) => cmd::items::link(ctx, &args),
        Command::Attach(args) => cmd::items::attach(ctx, &args),
        Command::Unlink(args) => cmd::items::unlink(ctx, &args),
        Command::Archive(args) => cmd::archive::archive(ctx, &args),
        Command::Repo(args) => cmd::repo::repo(ctx, &args),
        Command::Workflow(args) => cmd::workflow::workflow(ctx, &args),
        Command::Doctor(args) => cmd::doctor::doctor(ctx, &args),
        Command::Server(args) => cmd::server_admin::server(ctx, &args),
    }
}

/// Diagnostics go to stderr as `noted: warning: …`. Warnings and errors by default; `-q`
/// errors only; `-v` adds info, `-vv` debug, `-vvv` trace.
fn init_logging(global: &Global) {
    let level = match (global.quiet, global.verbose) {
        (true, _) => Level::ERROR,
        (false, 0) => Level::WARN,
        (false, 1) => Level::INFO,
        (false, 2) => Level::DEBUG,
        (false, _) => Level::TRACE,
    };
    // An error means that a subscriber is already set; there is nothing to do about it.
    let _ = tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(std::io::stderr)
        .event_format(Plain)
        .try_init();
}

/// The line format of §6: `noted: <level>: <message and fields>`.
struct Plain;

impl<S, N> FormatEvent<S, N> for Plain
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let level = match *event.metadata().level() {
            Level::ERROR => "error",
            Level::WARN => "warning",
            Level::INFO => "info",
            Level::DEBUG => "debug",
            Level::TRACE => "trace",
        };
        write!(writer, "noted: {level}: ")?;
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_notice_preserves_failure_after_a_raise() {
        let dir = tempfile::tempdir().unwrap();
        Store::init(dir.path(), "test").unwrap();
        let ctx = Context {
            global: Invocation {
                flags: Global {
                    store: Some(dir.path().into()),
                    ..Default::default()
                },
                observation: Some(OnceCell::new()),
            },
        };
        let command = || -> anyhow::Result<()> {
            let store = ctx.store()?;
            cmd::init::finish(&ctx, &store)?;
            anyhow::bail!("failure after raise")
        };
        let mut lines = Vec::new();
        assert_eq!(
            finish(&ctx, command(), |line| lines.push(line)),
            ExitCode::from(1)
        );
        assert_eq!(
            lines,
            [
                "noted: the store is now schema 2; noted 1.1 can no longer open it",
                "noted: error: failure after raise"
            ]
        );
    }
}
