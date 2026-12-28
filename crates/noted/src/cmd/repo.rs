//! `noted repo`: the repositories of an item (`docs/DESIGN.md` §6 "Repository commands (M12)").
//!
//! `add` and `edit` change the item through `noted_core::ops` and run no git. `clone`, `update`
//! and `status` call `noted-git`, the only crate that starts one; `path` and every other command
//! of this file start nothing.

use std::io::{IsTerminal, Write};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure};
use noted_core::item::ResourceKind;
use noted_core::repository::{HTTP_NOTICE, RepoInput, Repository, check_address};
use noted_core::{Expect, Hash, Item, ItemId, Resource, Store, ops};
use noted_git::{
    Calls, Cancel, CloneOptions, CloneOutcome, Mode, RealGit, Target, UpdateOptions, UpdateOutcome,
    choose_mode, clean_line, clone_repository, inspect, update_repository,
};

use crate::{Context, cli, resolve};

/// `noted repo …`.
pub fn repo(ctx: &Context, args: &cli::RepoArgs) -> anyhow::Result<()> {
    use cli::RepoCommand::*;
    match &args.command {
        Add {
            item,
            address,
            title,
            note,
        } => add(ctx, item, address, title, note),
        Edit {
            item,
            rid,
            address,
            branch,
            no_branch,
            title,
            note,
        } => edit(
            ctx,
            item,
            rid.as_deref(),
            Patch {
                address,
                branch,
                no_branch: *no_branch,
                title,
                note,
            },
        ),
        Clone {
            item,
            rid,
            depth,
            max_size,
            batch,
            interactive,
        } => clone(
            ctx,
            item,
            rid.as_deref(),
            *depth,
            *max_size,
            flag(*batch, *interactive),
        ),
        Update {
            item,
            rid,
            to,
            batch,
            interactive,
        } => update(
            ctx,
            item,
            rid.as_deref(),
            to.clone(),
            flag(*batch, *interactive),
        ),
        Status { item, rid } => status(ctx, item, rid.as_deref()),
        Path { item, rid } => path(ctx, item, rid.as_deref()),
    }
}

fn flag(batch: bool, interactive: bool) -> Option<Mode> {
    match (batch, interactive) {
        (true, _) => Some(Mode::Batch),
        (_, true) => Some(Mode::Interactive),
        _ => None,
    }
}

/// The item as read once at the start of a command, and the repository it works on.
struct Chosen {
    store: Store,
    id: ItemId,
    item: Item,
    hash: Hash,
    rid: String,
}

impl Chosen {
    fn resource(&self) -> anyhow::Result<&Resource> {
        self.item
            .resource(&self.rid)
            .ok_or_else(|| anyhow::anyhow!("item {} has no resource {}", self.id, self.rid))
    }

    fn target(&self) -> anyhow::Result<Target> {
        let resource = self.resource()?;
        let Some(repo) = resource.repository() else {
            bail!(
                "resource {} of item {} is not a repository",
                self.rid,
                self.id
            );
        };
        Ok(Target {
            item: self.id,
            rid: self.rid.clone(),
            address: repo.address.to_string(),
            git_ref: repo.git_ref.map(str::to_string),
            pin: repo.pin.map(str::to_string),
            hash: self.hash,
        })
    }
}

fn read(ctx: &Context, reference: &str) -> anyhow::Result<(Store, ItemId, Item, Hash)> {
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, reference)?;
    let (item, hash) = ops::load_item(&store, &id)?;
    Ok((store, id, item, hash))
}

/// What a person sees for a repository in a list: its title, else its host, else its address.
fn label(resource: &Resource) -> String {
    let text = match (&resource.title, resource.repository()) {
        (Some(title), _) => title.clone(),
        (None, Some(repo)) => repo.host().unwrap_or(repo.address).to_string(),
        (None, None) => String::new(),
    };
    clean_line(&text)
}

fn choose(ctx: &Context, reference: &str, rid: Option<&str>) -> anyhow::Result<Chosen> {
    let (store, id, item, hash) = read(ctx, reference)?;
    let rid = match rid {
        Some(rid) => match item.resource(rid) {
            Some(r) if r.kind() == ResourceKind::Repository => r.id.clone(),
            Some(_) => bail!(
                "resource {} of item {id} is not a repository",
                clean_line(rid)
            ),
            None => bail!("item {id} has no resource {}", clean_line(rid)),
        },
        None => {
            let repos: Vec<&Resource> = item
                .resources
                .iter()
                .filter(|r| r.kind() == ResourceKind::Repository)
                .collect();
            match repos.as_slice() {
                [] => bail!("item {id} has no repository"),
                [one] => one.id.clone(),
                many => bail!(
                    "item {id} has {} repositories; name one: {}",
                    many.len(),
                    many.iter()
                        .map(|r| format!("{} ({})", clean_line(&r.id), label(r)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            }
        }
    };
    Ok(Chosen {
        store,
        id,
        item,
        hash,
        rid,
    })
}

fn note_http(address: &str) {
    if check_address(address.trim())
        .is_ok_and(|kind| kind == noted_core::repository::AddressKind::Http)
    {
        eprintln!("noted: note: {HTTP_NOTICE}");
    }
}

fn add(
    ctx: &Context,
    reference: &str,
    address: &str,
    title: &Option<String>,
    note: &Option<String>,
) -> anyhow::Result<()> {
    let (store, id, _, hash) = read(ctx, reference)?;
    let input = RepoInput::parse(address)?;
    let http = input.address.clone();
    let (rid, _) = ops::add_repository(
        &store,
        &id,
        ops::NewRepository {
            input,
            title: title.clone(),
            note: note.clone(),
        },
        Expect::Hash(hash),
        &ctx.actor(&store)?,
    )?;
    if !ctx.global.quiet {
        println!("added repository {rid} to item {id}");
    }
    note_http(&http);
    Ok(())
}

struct Patch<'a> {
    address: &'a Option<String>,
    branch: &'a Option<String>,
    no_branch: bool,
    title: &'a Option<String>,
    note: &'a Option<String>,
}

fn edit(ctx: &Context, reference: &str, rid: Option<&str>, patch: Patch) -> anyhow::Result<()> {
    let chosen = choose(ctx, reference, rid)?;
    // Read for the printed line only: whether the op dropped the pin is read from the item after
    // it; this value never feeds a write.
    let had_pin = chosen.resource()?.git_pin.is_some();
    let patch = ops::RepositoryPatch {
        address: patch.address.clone(),
        git_ref: match (patch.branch, patch.no_branch) {
            (Some(branch), _) => Some(Some(branch.clone())),
            (None, true) => Some(None),
            (None, false) => None,
        },
        title: patch.title.clone().map(Some),
        note: patch.note.clone().map(Some),
    };
    let typed_address = patch.address.clone();
    let changed = ops::edit_repository(
        &chosen.store,
        &chosen.id,
        &chosen.rid,
        patch,
        Expect::Hash(chosen.hash),
        &ctx.actor(&chosen.store)?,
    )?;
    if changed.is_none() {
        if !ctx.global.quiet {
            println!("nothing changed");
        }
        return Ok(());
    }
    let (after, _) = ops::load_item(&chosen.store, &chosen.id)?;
    let now = after.resource(&chosen.rid);
    if !ctx.global.quiet && had_pin && now.is_some_and(|r| r.git_pin.is_none()) {
        println!("the pin was dropped; noted repo update pins again");
    }
    if let Some(address) = typed_address {
        note_http(&address);
    }
    Ok(())
}

fn short(commit: &str) -> String {
    clean_line(commit).chars().take(7).collect()
}

/// Shows the progress that the runner hands over: one rewritten line on a terminal, otherwise one
/// line for each 10 % and at most one a second. Interactive mode shows nothing: git writes its own.
struct Progress {
    show: bool,
    terminal: bool,
    width: usize,
    bucket: Option<u32>,
    last: Option<Instant>,
}

impl Progress {
    fn new(show: bool) -> Progress {
        Progress {
            show,
            terminal: std::io::stderr().is_terminal(),
            width: 0,
            bucket: None,
            last: None,
        }
    }

    fn line(&mut self, raw: &str) {
        let text = clean_line(raw);
        if !self.show || text.is_empty() {
            return;
        }
        let mut err = std::io::stderr().lock();
        if self.terminal {
            let pad = self.width.saturating_sub(text.chars().count());
            let _ = write!(err, "\r{text}{}", " ".repeat(pad));
            let _ = err.flush();
            self.width = text.chars().count();
            return;
        }
        let Some(percent) = percent_of(&text) else {
            return;
        };
        let bucket = percent / 10;
        let due = self.bucket != Some(bucket)
            && self
                .last
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(1));
        if due {
            let _ = writeln!(err, "{text}");
            self.bucket = Some(bucket);
            self.last = Some(Instant::now());
        }
    }

    /// Ends the rewritten line, so that the next line starts clean.
    fn finish(&mut self) {
        if self.show && self.terminal && self.width > 0 {
            eprintln!();
            self.width = 0;
        }
    }
}

fn percent_of(line: &str) -> Option<u32> {
    let end = line.find('%')?;
    let digits: String = line[..end]
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}

fn announce(ctx: &Context, text: &str) {
    if !ctx.global.quiet {
        eprintln!("{text}");
    }
}

/// Whether the stored address, reference and pin pass the check that `show` uses: a target that
/// fails it is refused by `noted-git`, and that sentence is then the only line.
fn passes_check(target: &Target) -> bool {
    Repository {
        address: &target.address,
        git_ref: target.git_ref.as_deref(),
        pin: target.pin.as_deref(),
    }
    .kind()
    .is_ok()
}

fn with_ref(target: &Target) -> String {
    target
        .git_ref
        .as_deref()
        .map(|git_ref| format!(" ({})", clean_line(git_ref)))
        .unwrap_or_default()
}

/// Turns SIGINT, SIGTERM and SIGHUP into a `Cancel` for as long as it lives, so that `noted` does
/// not end before the action has returned: the runner stops `git` (its group, in batch mode) and
/// the clone's `.new-…` is removed, and only then does the command fail with `stopped`. The
/// handlers are in place when `watch` returns, before any call is made. A second signal while the
/// stop is under way only cancels again: the stop is bounded (`GIT_STOP_GRACE`, then `KILL`), and
/// ending `noted` earlier would leave `git` behind.
struct Interrupts {
    done: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Interrupts {
    fn watch(cancel: &Cancel) -> anyhow::Result<Interrupts> {
        use tokio::signal::unix::{SignalKind, signal};
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (int, term, hup) = {
            let _inside = runtime.enter();
            (
                signal(SignalKind::interrupt())?,
                signal(SignalKind::terminate())?,
                signal(SignalKind::hangup())?,
            )
        };
        let (done, finished) = tokio::sync::oneshot::channel::<()>();
        let cancel = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("noted-interrupts".into())
            .spawn(move || {
                let (mut int, mut term, mut hup) = (int, term, hup);
                runtime.block_on(async {
                    let mut finished = finished;
                    loop {
                        tokio::select! {
                            _ = int.recv() => cancel.cancel(),
                            _ = term.recv() => cancel.cancel(),
                            _ = hup.recv() => cancel.cancel(),
                            _ = &mut finished => break,
                        }
                    }
                });
            })?;
        Ok(Interrupts {
            done: Some(done),
            thread: Some(thread),
        })
    }
}

impl Drop for Interrupts {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            let _ = done.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn mode_of(flag: Option<Mode>) -> Mode {
    choose_mode(
        flag,
        std::io::stdin().is_terminal(),
        std::io::stderr().is_terminal(),
    )
}

fn clone(
    ctx: &Context,
    reference: &str,
    rid: Option<&str>,
    depth: Option<u32>,
    max_size: Option<u64>,
    flag: Option<Mode>,
) -> anyhow::Result<()> {
    let chosen = choose(ctx, reference, rid)?;
    let target = chosen.target()?;
    let mode = mode_of(flag);
    let calls = Calls::new(chosen.store.dir(), &chosen.id, &chosen.rid, Mode::Batch)?;
    let dir = calls.clone_dir();
    let exists = std::fs::symlink_metadata(&dir).is_ok();
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if passes_check(&target) {
        announce(
            ctx,
            &if exists {
                format!("checking the clone in .noted/repos/{}", clean_line(&name))
            } else {
                format!(
                    "cloning {}{} into .noted/repos/{}",
                    clean_line(&target.address),
                    with_ref(&target),
                    clean_line(&name)
                )
            },
        );
    }
    let mut progress = Progress::new(!ctx.global.quiet && mode == Mode::Batch);
    let cancel = Cancel::new();
    let _interrupts = Interrupts::watch(&cancel)?;
    let result = clone_repository(
        &RealGit::new(),
        &chosen.store,
        &target,
        CloneOptions {
            depth,
            max_bytes: max_size,
            mode,
        },
        &cancel,
        &mut |line| progress.line(line),
    );
    progress.finish();
    let said = match result? {
        CloneOutcome::Cloned { commit, pinned } => {
            let mut said = format!("cloned at {}{}", short(&commit), with_ref(&target));
            if pinned {
                said.push_str(&format!("; pinned {}", short(&commit)));
            }
            said
        }
        CloneOutcome::Moved { commit } => format!("moved the clone to {}", short(&commit)),
        CloneOutcome::AlreadyAtPin => "already at the pin".to_string(),
        CloneOutcome::NotMoved(text) => bail!("{}", clean_line(&text)),
        CloneOutcome::PinMissing => bail!(
            "the pin {} could not be fetched; the clone is not at the pin; noted repo update pins the tip",
            short(target.pin.as_deref().unwrap_or_default())
        ),
    };
    if !ctx.global.quiet {
        println!("{said}");
    }
    Ok(())
}

fn update(
    ctx: &Context,
    reference: &str,
    rid: Option<&str>,
    to: Option<String>,
    flag: Option<Mode>,
) -> anyhow::Result<()> {
    let chosen = choose(ctx, reference, rid)?;
    let target = chosen.target()?;
    let mode = mode_of(flag);
    let to_given = to.is_some();
    if passes_check(&target) {
        announce(
            ctx,
            &format!(
                "updating {}{}",
                clean_line(&target.address),
                with_ref(&target)
            ),
        );
    }
    let mut progress = Progress::new(!ctx.global.quiet && mode == Mode::Batch);
    let cancel = Cancel::new();
    let _interrupts = Interrupts::watch(&cancel)?;
    let result = update_repository(
        &RealGit::new(),
        &chosen.store,
        &target,
        UpdateOptions { to, mode },
        &cancel,
        &mut |line| progress.line(line),
    );
    progress.finish();
    let lines = match result? {
        UpdateOutcome::Pinned { commit, moved } => vec![if moved {
            format!("pinned {}; the clone moved to it", short(&commit))
        } else {
            format!("pinned {}; the clone is at it", short(&commit))
        }],
        UpdateOutcome::AlreadyTip if to_given => vec!["the pin is already that commit".to_string()],
        UpdateOutcome::AlreadyTip => vec!["the pin is already the tip".to_string()],
        UpdateOutcome::PinnedNotMoved { commit, why } => vec![
            format!(
                "pinned {}; the clone was not moved ({})",
                short(&commit),
                clean_line(&why)
            ),
            "the pin is stored in the item and changes for every device that syncs it; this clone stays where it was"
                .to_string(),
        ],
    };
    if !ctx.global.quiet {
        for line in lines {
            println!("{line}");
        }
    }
    Ok(())
}

fn status(ctx: &Context, reference: &str, rid: Option<&str>) -> anyhow::Result<()> {
    let chosen = choose(ctx, reference, rid)?;
    let target = chosen.target()?;
    let state = inspect(&RealGit::new(), chosen.store.dir(), &target, &Cancel::new())?;
    let resource = chosen.resource()?;
    let title = label(resource);
    let calls = Calls::new(chosen.store.dir(), &chosen.id, &chosen.rid, Mode::Batch)?;
    println!("repository {}  {title}", clean_line(&chosen.rid));
    println!("  address  {}", clean_line(&target.address));
    if let Some(git_ref) = &target.git_ref {
        println!("  branch   {}", clean_line(git_ref));
    }
    if let Some(pin) = &target.pin {
        println!("  pin      {}", clean_line(pin));
    }
    if state != noted_git::CloneState::NoClone {
        println!("  clone    {}", calls.clone_dir().display());
    }
    println!("  state    {state}");
    Ok(())
}

fn path(ctx: &Context, reference: &str, rid: Option<&str>) -> anyhow::Result<()> {
    let chosen = choose(ctx, reference, rid)?;
    let calls = Calls::new(chosen.store.dir(), &chosen.id, &chosen.rid, Mode::Batch)?;
    let dir = calls.clone_dir();
    let exists = std::fs::symlink_metadata(&dir).is_ok_and(|meta| meta.file_type().is_dir());
    ensure!(exists, "{}", no_clone(&chosen));
    println!("{}", dir.display());
    Ok(())
}

fn no_clone(chosen: &Chosen) -> String {
    let command = chosen
        .resource()
        .ok()
        .and_then(Resource::repository)
        .and_then(|repo| repo.clone_command(&chosen.id, &chosen.rid))
        .unwrap_or_else(|| "noted repo clone".to_string());
    format!("no clone on this device ({command})")
}
