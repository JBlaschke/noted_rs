//! `update_repository` (`repositories.md` §7.3): fetch the reference again and pin the tip, then
//! move HEAD to it when nothing is lost. The one command that moves a pin.
//!
//! A cancel is read as in `clone.rs`: before every call and while one runs. Before the pin is
//! written it leaves the pin and the clone as they were (a fetch leaves objects and
//! `refs/noted/tip` behind, as F2 showed); after the write, a failure or a cancel of the move is
//! [`UpdateOutcome::PinnedNotMoved`], because the pin is written and the caller must be told.

use noted_core::Store;
use noted_core::repository::check_pin;

use crate::clone::{Refusal, ensure_commit, fetch_tip, lock, move_head, prepare, stop, write_pin};
use crate::inspect::{Ctx, Seen, read_state, recheck};
use crate::text::short_commit;
use crate::{
    Calls, Cancel, GitFailure, GitRunner, Place, Target, UpdateOptions, UpdateOutcome, clean_line,
};

/// `noted repo update`: pins the tip of the reference (or `--to COMMIT`) and moves the clone.
pub fn update_repository(
    runner: &dyn GitRunner,
    store: &Store,
    t: &Target,
    opts: UpdateOptions,
    cancel: &Cancel,
    progress: &mut dyn FnMut(&str),
) -> Result<UpdateOutcome, GitFailure> {
    let calls = Calls::new(store.dir(), &t.item, &t.rid, opts.mode)?;
    let ctx = Ctx::new(runner, &calls, t, cancel);
    prepare(&ctx)?;
    if let Some(to) = &opts.to {
        check_pin(to).map_err(|error| {
            GitFailure::BadValue(format!("this commit fails its check: {error}"))
        })?;
    }
    let _lock = lock(&calls)?;
    let read = read_state(&ctx, None)?;
    let Some(seen) = read.seen else {
        return Err(stop(&ctx, &read.state));
    };
    let commit = match &opts.to {
        None => tip(&ctx, progress)?,
        Some(to) => match ensure_commit(&ctx, to, progress)? {
            Ok(id) => id,
            Err(reason) => {
                return Err(GitFailure::Git(format!(
                    "the commit {} is not in the clone and the host did not give it: {reason}",
                    short_commit(to)
                )));
            }
        },
    };
    if t.pin.as_deref() == Some(commit.as_str()) {
        return Ok(UpdateOutcome::AlreadyTip);
    }
    if !write_pin(store, t, &commit)? {
        return Ok(UpdateOutcome::AlreadyTip);
    }
    Ok(match moved(&ctx, &seen, &commit) {
        Ok(Ok(moved)) => UpdateOutcome::Pinned { commit, moved },
        Ok(Err(refusal)) => UpdateOutcome::PinnedNotMoved {
            commit,
            why: clean_line(&refusal.update_text()),
        },
        Err(failure) => UpdateOutcome::PinnedNotMoved {
            commit,
            why: clean_line(&failure.to_string()),
        },
    })
}

/// C3 and C2 on `refs/noted/tip`: the commit of the tip.
fn tip(ctx: &Ctx<'_>, progress: &mut dyn FnMut(&str)) -> Result<String, GitFailure> {
    let output = fetch_tip(ctx, progress)?;
    if output.code != Some(0) {
        return Err(ctx.fail(&output));
    }
    ctx.resolve(Place::Clone, "refs/noted/tip")?
        .ok_or_else(|| GitFailure::Git("the fetch left no tip in the clone".to_string()))
}

/// Moves HEAD to `commit` under the rule of §7.2.4, with C5 and the six names read again after
/// the fetch (it may have taken minutes): a HEAD that is not where `inspect` saw it is not moved.
fn moved(ctx: &Ctx<'_>, seen: &Seen, commit: &str) -> Result<Result<bool, Refusal>, GitFailure> {
    if seen.head == commit {
        return Ok(Ok(false));
    }
    let now = recheck(ctx, seen)?;
    if now.head != seen.head || now.detached != seen.detached {
        return Ok(Err(Refusal::Changed));
    }
    Ok(move_head(ctx, &now, commit)?.map(|()| true))
}
