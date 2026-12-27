//! `clone_repository` (`repositories.md` §7.2), and what `update_repository` shares with it: the
//! checks, the per-clone lock, the move of HEAD, the one deletion and the one write.
//!
//! What a cancel does (`GitRunner::run` reads the token before it starts a call and while one
//! runs, and `FakeGit` before it answers): a new clone is made in `.new-ITEMID-RID` and every
//! call that can fail or be stopped runs before the rename, so a failure, a cancel, a timeout or a
//! clone that grew too big removes `.new-ITEMID-RID` and leaves no clone and no pin. Right after
//! `git clone` returns, and again right before the rename, `.new-ITEMID-RID` must still be a real
//! directory (`check_new`): a link put there meanwhile is not read through and not moved, and
//! nothing at that name is removed. After the last call the action finishes (the rename and the
//! write are a moment) and a cancel that arrives then is too late: the clone is complete and its
//! pin, if it had none, is written. When the item changed meanwhile that write is refused as
//! stale: the clone stays, no pin is written (there is no second try with a newer hash) and the
//! answer is [`CloneOutcome::NotMoved`] with the way on, `noted repo update`.

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use noted_core::ops::{self, PinChange};
use noted_core::repository::{Repository, check_pin, check_ref, shell_quote};
use noted_core::{Expect, Store};
use rustix::fs::{FlockOperation, OFlags, flock};
use rustix::io::Errno;

use crate::inspect::{Ctx, NOT_A_LIST, Read, SEVERAL_VALUES, Seen, read_state};
use crate::text::short_commit;
use crate::{
    Calls, Cancel, CloneOptions, CloneOutcome, CloneState, GitFailure, GitOutput, GitRunner,
    Operation, Place, Target, TipSource, clean_line,
};

/// The name `noted-git` gives the event of its one write.
pub(crate) const ACTOR: &str = "git";

pub(crate) fn io_failure(what: &str, path: &Path, error: &io::Error) -> GitFailure {
    GitFailure::Git(clean_line(&format!("{what} {}: {error}", path.display())))
}

/// The directory of every call exists, then C0, then the checks of the stored values: a value
/// that fails its check is never given to `git`.
pub(crate) fn prepare(ctx: &Ctx<'_>) -> Result<(), GitFailure> {
    let repos = ctx.calls.repos_dir();
    fs::create_dir_all(repos).map_err(|error| io_failure("cannot make", repos, &error))?;
    ctx.version()?;
    check_target(ctx.t)
}

fn check_target(t: &Target) -> Result<(), GitFailure> {
    let address_only = Repository {
        address: &t.address,
        git_ref: None,
        pin: None,
    };
    let address_failed =
        |error: String| GitFailure::BadValue(format!("this address fails its check: {error}"));
    address_only
        .kind()
        .map_err(|error| address_failed(error.to_string()))?;
    if let Some(git_ref) = &t.git_ref {
        check_ref(git_ref).map_err(|error| {
            GitFailure::BadValue(format!("this reference fails its check: {error}"))
        })?;
    }
    if let Some(pin) = &t.pin {
        check_pin(pin)
            .map_err(|error| GitFailure::BadValue(format!("this pin fails its check: {error}")))?;
    }
    let repo = Repository {
        address: &t.address,
        git_ref: t.git_ref.as_deref(),
        pin: t.pin.as_deref(),
    };
    repo.kind()
        .map_err(|error| address_failed(error.to_string()))?;
    if repo.clone_address().is_none() {
        return Err(GitFailure::BadValue(
            "this address fails its check; nothing was run".to_string(),
        ));
    }
    Ok(())
}

/// The advisory lock of one clone; the kernel drops it when the file is closed or the process ends.
#[derive(Debug)]
pub(crate) struct CloneLock {
    _file: File,
}

/// Takes `.noted/repos/.lock-ITEMID-RID` without waiting; another holder is [`GitFailure::Busy`].
/// The file is opened by `std` with close-on-exec, so no `git` child inherits the lock.
pub(crate) fn lock(calls: &Calls) -> Result<CloneLock, GitFailure> {
    let path = calls.lock_path();
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(OFlags::NOFOLLOW.bits() as i32)
        .open(&path)
        .map_err(|error| io_failure("cannot open the lock file", &path, &error))?;
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(CloneLock { _file: file }),
        Err(Errno::WOULDBLOCK) => Err(GitFailure::Busy),
        Err(error) => Err(io_failure(
            "cannot lock",
            &path,
            &io::Error::from_raw_os_error(error.raw_os_error()),
        )),
    }
}

/// R4, the one deletion: the `.new-ITEMID-RID` that this action made. Only a real directory
/// (`symlink_metadata`, so a link is neither followed nor removed) that is a direct child of
/// `.noted/repos`; nothing else is ever removed. A failure to remove it is left for the next
/// clone of the same resource, which removes it first.
pub(crate) fn remove_new(calls: &Calls) {
    let new = calls.new_dir();
    // A second guard that no caller can reach: `Calls` builds `new_dir` from `repos_dir` and a
    // resource id that passed `is_short_id`, so the parent is always `repos_dir`. The first guard
    // is held by `calls.rs` `a_resource_id_that_is_not_a_short_id_builds_no_calls` and by
    // `noted-core` `tests/repository.rs` `the_directory_of_a_clone_is_the_item_and_the_resource`.
    if new.parent() != Some(calls.repos_dir()) {
        return;
    }
    if let Ok(meta) = fs::symlink_metadata(&new)
        && meta.file_type().is_dir()
    {
        let _ = fs::remove_dir_all(&new);
    }
}

/// A `.new-ITEMID-RID` left by a crash is removed, if it is a real directory; anything else at
/// that name is not `noted`'s and stops the clone.
fn clear_stale(calls: &Calls) -> Result<(), GitFailure> {
    let new = calls.new_dir();
    match fs::symlink_metadata(&new) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_failure("cannot read", &new, &error)),
        Ok(meta) if meta.file_type().is_dir() => fs::remove_dir_all(&new)
            .map_err(|error| io_failure("cannot remove the unfinished clone", &new, &error)),
        Ok(_) => Err(not_made_by_noted(&new)),
    }
}

fn not_made_by_noted(new: &Path) -> GitFailure {
    GitFailure::NotAllowed(format!(
        "{} is not a directory that noted made; move it away and run noted repo clone again",
        shell_quote(&clean_line(&new.to_string_lossy()))
    ))
}

/// `.new-ITEMID-RID` is still a real directory (`symlink_metadata`: a link is not followed). It
/// is checked right after `git clone` returns, before a call reads from it, and again right
/// before the rename: a link put there while git ran is refused, and nothing is removed.
fn check_new(calls: &Calls) -> Result<(), GitFailure> {
    let new = calls.new_dir();
    match fs::symlink_metadata(&new) {
        Ok(meta) if meta.file_type().is_dir() => Ok(()),
        Ok(_) => Err(not_made_by_noted(&new)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(GitFailure::NotAllowed(format!(
                "{} was taken away while git was running; run noted repo clone again",
                shell_quote(&clean_line(&new.to_string_lossy()))
            )))
        }
        Err(error) => Err(io_failure("cannot read", &new, &error)),
    }
}

/// The sentence for a state that stops `clone` and `update` (§7.4).
pub(crate) fn stop(ctx: &Ctx<'_>, state: &CloneState) -> GitFailure {
    let dir = shell_quote(&clean_line(&ctx.calls.clone_dir().to_string_lossy()));
    match state {
        CloneState::NoClone => GitFailure::NotAllowed(
            "no clone on this device; noted repo clone makes one".to_string(),
        ),
        CloneState::Broken => GitFailure::NotAllowed(format!(
            "the directory {dir} is not a git repository; move it away and run noted repo clone"
        )),
        // `git remote set-url` stops with "could not set" on several values and leaves an
        // included one alone, so for these the only way out is to move the directory away. A
        // single stored value that starts with the same words only loses the second hint.
        CloneState::Elsewhere { origin, .. }
            if origin.starts_with(SEVERAL_VALUES) || origin.starts_with(NOT_A_LIST) =>
        {
            GitFailure::NotAllowed(format!(
                "{state}; move the directory {dir} away and run noted repo clone"
            ))
        }
        CloneState::Elsewhere { expected, .. } => GitFailure::NotAllowed(format!(
            "{state}; move the directory {dir} away and run noted repo clone, or, if the old \
             address was a rename of the same repository, run git -C {dir} remote set-url origin \
             {} yourself",
            shell_quote(&clean_line(expected))
        )),
        _ => GitFailure::Git("the clone is in a state that does not stop an action".to_string()),
    }
}

/// Why HEAD stayed where it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    Operation(Operation),
    Changes(Option<String>),
    NoRef,
    Changed,
    Git(String),
}

impl Refusal {
    /// The sentence of `clone` (§7.2.4).
    pub(crate) fn clone_text(&self) -> String {
        match self {
            Refusal::Operation(operation) => format!(
                "{operation} is in progress in the clone; finish or abort it first; nothing was moved"
            ),
            Refusal::Changes(said) => {
                let mut text =
                    "the clone has tracked changes (or commits on no branch); nothing was moved"
                        .to_string();
                if let Some(said) = said {
                    text.push_str(&format!("; git said: {said}"));
                }
                text
            }
            Refusal::NoRef => {
                "the clone has tracked changes (or commits on no branch); nothing was moved"
                    .to_string()
            }
            Refusal::Changed => {
                "the clone changed while git was running; nothing was moved".to_string()
            }
            Refusal::Git(line) => format!("nothing was moved: git said {line}"),
        }
    }

    /// The words in the brackets of `update` (§7.3.4): `the clone was not moved (…)`.
    pub(crate) fn update_text(&self) -> String {
        match self {
            Refusal::Operation(operation) => format!("{operation} is in progress"),
            Refusal::Changes(Some(said)) => format!("tracked changes; git said: {said}"),
            Refusal::Changes(None) => "tracked changes".to_string(),
            Refusal::NoRef => "HEAD is on no branch or tag".to_string(),
            Refusal::Changed => "the clone changed while git was running".to_string(),
            Refusal::Git(line) => format!("git said: {line}"),
        }
    }
}

/// The rule of §7.2.4: an operation in progress, tracked changes and a HEAD that no ref holds
/// keep HEAD where it is.
pub(crate) fn blocked(seen: &Seen) -> Option<Refusal> {
    let flags = &seen.flags;
    if let Some(operation) = flags.operation {
        Some(Refusal::Operation(operation))
    } else if flags.tracked_changes {
        Some(Refusal::Changes(seen.said.clone()))
    } else if flags.head_on_no_ref {
        Some(Refusal::NoRef)
    } else {
        None
    }
}

fn first_line(output: &GitOutput) -> String {
    output
        .stderr_tail
        .iter()
        .map(|line| clean_line(line))
        .find(|line| !line.is_empty())
        .unwrap_or_else(|| match output.code {
            Some(code) => format!("exit code {code} and no message"),
            None => "no message".to_string(),
        })
}

/// C4 when the rule allows it. A C4 that git itself refuses (exit code 1 or 128) is a refusal,
/// never retried; any other failure is an error.
pub(crate) fn move_head(
    ctx: &Ctx<'_>,
    seen: &Seen,
    commit: &str,
) -> Result<Result<(), Refusal>, GitFailure> {
    if let Some(refusal) = blocked(seen) {
        return Ok(Err(refusal));
    }
    let output = ctx.run(&ctx.calls.switch(Place::Clone, commit)?, &mut |_| {})?;
    match output.code {
        Some(0) => Ok(Ok(())),
        Some(1) | Some(128) => Ok(Err(Refusal::Git(first_line(&output)))),
        _ => Err(ctx.fail(&output)),
    }
}

/// C3: the tip of the reference into `refs/noted/tip`: the branch first, the tag when there is
/// no such branch, the default branch when no reference is stored. The answer of the last call
/// made; its exit code is the caller's to read.
pub(crate) fn fetch_tip(
    ctx: &Ctx<'_>,
    progress: &mut dyn FnMut(&str),
) -> Result<GitOutput, GitFailure> {
    let Some(git_ref) = ctx.t.git_ref.as_deref() else {
        return ctx.run(
            &ctx.calls.fetch_tip(Place::Clone, TipSource::Head)?,
            progress,
        );
    };
    let output = ctx.run(
        &ctx.calls
            .fetch_tip(Place::Clone, TipSource::Branch(git_ref))?,
        &mut *progress,
    )?;
    let missing = output
        .stderr_tail
        .iter()
        .any(|line| line.contains("couldn't find remote ref"));
    if output.code == Some(0) || !missing {
        return Ok(output);
    }
    ctx.run(
        &ctx.calls.fetch_tip(Place::Clone, TipSource::Tag(git_ref))?,
        progress,
    )
}

/// Brings `commit` into the clone: C2, then C3 and C2, then C3b and C2. `Ok(Err(reason))` when
/// the host did not give it (a call that exited with something else than 0 is "did not give it",
/// the reason is git's first line); a stopped, timed out or unreadable call is an error.
pub(crate) fn ensure_commit(
    ctx: &Ctx<'_>,
    commit: &str,
    progress: &mut dyn FnMut(&str),
) -> Result<Result<String, String>, GitFailure> {
    if let Some(id) = ctx.resolve(Place::Clone, commit)? {
        return Ok(Ok(id));
    }
    let tip = fetch_tip(ctx, &mut *progress)?;
    if tip.code == Some(0)
        && let Some(id) = ctx.resolve(Place::Clone, commit)?
    {
        return Ok(Ok(id));
    }
    let output = ctx.run(
        &ctx.calls.fetch_commit(Place::Clone, commit)?,
        &mut *progress,
    )?;
    if output.code != Some(0) {
        return Ok(Err(first_line(&output)));
    }
    match ctx.resolve(Place::Clone, commit)? {
        Some(id) => Ok(Ok(id)),
        None => Ok(Err("the fetch did not bring it".to_string())),
    }
}

/// The one write: the pin, with the address and reference of the target and the hash the caller
/// saw. `false`: the pin was what is stored and nothing was written.
pub(crate) fn write_pin(store: &Store, t: &Target, commit: &str) -> Result<bool, GitFailure> {
    let change = PinChange {
        address: t.address.clone(),
        git_ref: t.git_ref.clone(),
        pin: Some(commit.to_string()),
    };
    match ops::pin_repository(store, &t.item, &t.rid, change, Expect::Hash(t.hash), ACTOR) {
        Ok(written) => Ok(written.is_some()),
        Err(error) if error.is_stale() => Err(GitFailure::Stale),
        Err(error) => Err(GitFailure::Store(error)),
    }
}

/// `noted repo clone`: puts the repository on this device at its pin.
pub fn clone_repository(
    runner: &dyn GitRunner,
    store: &Store,
    t: &Target,
    opts: CloneOptions,
    cancel: &Cancel,
    progress: &mut dyn FnMut(&str),
) -> Result<CloneOutcome, GitFailure> {
    let calls = Calls::new(store.dir(), &t.item, &t.rid, opts.mode)?;
    let ctx = Ctx::new(runner, &calls, t, cancel);
    prepare(&ctx)?;
    let _lock = lock(&calls)?;
    let read = read_state(&ctx, None)?;
    match &read.state {
        CloneState::NoClone => fresh(&ctx, store, &opts, progress),
        CloneState::Broken | CloneState::Elsewhere { .. } => Err(stop(&ctx, &read.state)),
        _ => existing(&ctx, read, progress),
    }
}

enum Built {
    /// The clone is at this commit and the target has no pin to write.
    Head(String),
    /// The clone is at the pin, which is this commit.
    Pinned(String),
    /// The pin could not be fetched; the clone is at the tip.
    Missing,
}

/// A new clone: everything that can fail or be stopped runs in `N`, then the rename, then the
/// write of the pin that a target without one gets.
fn fresh(
    ctx: &Ctx<'_>,
    store: &Store,
    opts: &CloneOptions,
    progress: &mut dyn FnMut(&str),
) -> Result<CloneOutcome, GitFailure> {
    let calls = ctx.calls;
    clear_stale(calls)?;
    let built = match build(ctx, opts, progress) {
        Ok(built) => built,
        Err(error) => {
            remove_new(calls);
            return Err(error);
        }
    };
    if let Err(error) = check_new(calls) {
        remove_new(calls);
        return Err(error);
    }
    let (new, dir) = (calls.new_dir(), calls.clone_dir());
    if let Err(error) = fs::rename(&new, &dir) {
        remove_new(calls);
        return Err(io_failure("cannot move the new clone to", &dir, &error));
    }
    match built {
        Built::Missing => Ok(CloneOutcome::PinMissing),
        Built::Pinned(commit) => Ok(CloneOutcome::Cloned {
            commit,
            pinned: false,
        }),
        Built::Head(commit) => match write_pin(store, ctx.t, &commit) {
            Ok(pinned) => Ok(CloneOutcome::Cloned { commit, pinned }),
            // The clone is made and stays: the answer says so, and that no pin was written.
            Err(GitFailure::Stale) => Ok(CloneOutcome::NotMoved(format!(
                "the clone is made at {}; the item changed while git was running, so the pin \
                 was not written; noted repo update pins the tip",
                short_commit(&commit)
            ))),
            Err(other) => Err(other),
        },
    }
}

fn build(
    ctx: &Ctx<'_>,
    opts: &CloneOptions,
    progress: &mut dyn FnMut(&str),
) -> Result<Built, GitFailure> {
    let call = ctx
        .calls
        .clone_new(&ctx.repo(), opts.depth, opts.max_bytes)?;
    ctx.must(&call, &mut *progress)?;
    check_new(ctx.calls)?;
    let head = ctx.resolve(Place::New, "HEAD")?.ok_or_else(|| {
        GitFailure::Git(
            "the repository has no commit yet, so there is nothing to clone".to_string(),
        )
    })?;
    let Some(pin) = &ctx.t.pin else {
        return Ok(Built::Head(head));
    };
    let mut found = ctx.resolve(Place::New, pin)?;
    if found.is_none() {
        let output = ctx.run(&ctx.calls.fetch_commit(Place::New, pin)?, &mut *progress)?;
        if output.code == Some(0) {
            found = ctx.resolve(Place::New, pin)?;
        }
    }
    let Some(id) = found else {
        return Ok(Built::Missing);
    };
    if id != head {
        ctx.must(&ctx.calls.switch(Place::New, &id)?, &mut |_| {})?;
    }
    Ok(Built::Pinned(id))
}

/// A clone that exists: nothing is written, and HEAD moves to the pin only when nothing is lost.
fn existing(
    ctx: &Ctx<'_>,
    mut read: Read,
    progress: &mut dyn FnMut(&str),
) -> Result<CloneOutcome, GitFailure> {
    if let CloneState::PinMissing { pin, .. } = &read.state {
        if ensure_commit(ctx, &pin.clone(), progress)?.is_err() {
            return Ok(CloneOutcome::PinMissing);
        }
        read = read_state(ctx, read.seen.as_ref())?;
    }
    let Some(pin) = ctx.t.pin.as_deref() else {
        return Ok(CloneOutcome::NotMoved(
            "the reference has no pin; nothing was changed; noted repo update pins the tip"
                .to_string(),
        ));
    };
    match &read.state {
        CloneState::AtPin { .. } => Ok(CloneOutcome::AlreadyAtPin),
        CloneState::PinMissing { .. } => Ok(CloneOutcome::PinMissing),
        CloneState::Behind { .. } | CloneState::Ahead { .. } | CloneState::Diverged { .. } => {
            let Some(seen) = &read.seen else {
                return Ok(CloneOutcome::PinMissing);
            };
            match move_head(ctx, seen, pin)? {
                Ok(()) => Ok(CloneOutcome::Moved {
                    commit: pin.to_string(),
                }),
                Err(refusal) => Ok(CloneOutcome::NotMoved(refusal.clone_text())),
            }
        }
        other => Err(stop(ctx, other)),
    }
}
