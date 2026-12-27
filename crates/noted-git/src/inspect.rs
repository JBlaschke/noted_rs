//! `inspect`: the state of one clone on this device (`repositories.md` §7.1), from local calls
//! only, and the readings that `clone` and `update` share with it.
//!
//! What bounds the output of each call that is parsed. Only C5 comes back cut: the runner keeps
//! the first `GIT_MAX_OUTPUT_BYTES` of its standard output and says nothing; every other call
//! whose standard output passes the bound is a `GitError::Io` of the runner, and the action stops
//! with that sentence (none of them can reach it in practice):
//! * C5 prints its `# branch.*` headers first, a few hundred bytes; a cut can only lose entries
//!   behind them, and an answer as long as the bound is read as `tracked changes`. That check is
//!   what makes the runner's exception safe.
//! * C6 (`--includes --get-all -z`) prints every value, each ended by a NUL; one value is as long
//!   as the address, and it passes the bound only for values longer than that together (a
//!   configuration edited by hand), and the action then stops with the sentence of the runner.
//! * C7 is `--count=1`: one name, or nothing.
//! * C2, C8, C9 and C10 print one id, nothing, one number and one word.

use std::fs;
use std::io;
use std::path::Path;

use noted_core::limits;
use noted_core::repository::{Repository, check_pin};

use crate::{
    Calls, Cancel, CloneFlags, CloneState, Explain, GitCall, GitFailure, GitOutput, GitRunner,
    Mode, Operation, Place, Target, check_version, clean_line, explain,
};

/// What a call of an action needs: the runner, the builders, the target and the cancel token.
#[derive(Clone, Copy)]
pub(crate) struct Ctx<'a> {
    pub runner: &'a dyn GitRunner,
    pub calls: &'a Calls,
    pub t: &'a Target,
    pub cancel: &'a Cancel,
}

impl<'a> Ctx<'a> {
    pub(crate) fn new(
        runner: &'a dyn GitRunner,
        calls: &'a Calls,
        t: &'a Target,
        cancel: &'a Cancel,
    ) -> Ctx<'a> {
        Ctx {
            runner,
            calls,
            t,
            cancel,
        }
    }

    pub(crate) fn repo(&self) -> Repository<'a> {
        Repository {
            address: &self.t.address,
            git_ref: self.t.git_ref.as_deref(),
            pin: self.t.pin.as_deref(),
        }
    }

    /// Runs one call; what the runner could not do is a [`GitFailure`].
    pub(crate) fn run(
        &self,
        call: &GitCall,
        line: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitFailure> {
        self.runner
            .run(call, self.cancel, line)
            .map_err(GitFailure::from)
    }

    /// Runs a call whose progress nobody shows.
    fn local(&self, call: &GitCall) -> Result<GitOutput, GitFailure> {
        self.run(call, &mut |_| {})
    }

    /// The sentence for a call that exited with something else than 0.
    pub(crate) fn fail(&self, output: &GitOutput) -> GitFailure {
        let item = self.t.item.to_string();
        let repo = self.repo();
        explain(
            output,
            &Explain {
                host: repo.host().unwrap_or(""),
                git_ref: self.t.git_ref.as_deref(),
                item: &item,
                rid: &self.t.rid,
            },
        )
    }

    /// Runs a call that must exit with 0.
    pub(crate) fn must(
        &self,
        call: &GitCall,
        line: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitFailure> {
        let output = self.run(call, line)?;
        if output.code == Some(0) {
            Ok(output)
        } else {
            Err(self.fail(&output))
        }
    }

    /// C0: git is there and is 2.30 or newer.
    pub(crate) fn version(&self) -> Result<(), GitFailure> {
        let output = self.must(&self.calls.version(), &mut |_| {})?;
        check_version(&output.stdout).map(|_| ())
    }

    /// C2: the full id of the commit that `commit` names in the clone, `None` when it has none.
    pub(crate) fn resolve(&self, at: Place, commit: &str) -> Result<Option<String>, GitFailure> {
        let output = self.local(&self.calls.has_commit(at, commit)?)?;
        match output.code {
            Some(0) => {
                let id = text(&output).trim().to_string();
                if check_pin(&id).is_err() {
                    return Err(GitFailure::Git(
                        "git printed something that is not a commit id".to_string(),
                    ));
                }
                Ok(Some(id))
            }
            Some(1) => Ok(None),
            _ => Err(self.fail(&output)),
        }
    }

    /// C5, read.
    pub(crate) fn status(&self, at: Place) -> Result<Status, GitFailure> {
        let output = self.local(&self.calls.status(at)?)?;
        if output.code != Some(0) {
            return Err(self.fail(&output));
        }
        Ok(parse_status(&output))
    }

    /// C7: whether a branch, a tag, a remote-tracking ref or a ref of `noted` holds HEAD.
    pub(crate) fn held(&self, at: Place) -> Result<bool, GitFailure> {
        let output = self.local(&self.calls.orphan(at)?)?;
        if output.code != Some(0) {
            return Err(self.fail(&output));
        }
        Ok(!text(&output).trim().is_empty())
    }

    /// C8: whether `ancestor` is an ancestor of `descendant`.
    fn is_ancestor(&self, at: Place, ancestor: &str, descendant: &str) -> Result<bool, GitFailure> {
        let output = self.local(&self.calls.ancestor(at, ancestor, descendant)?)?;
        match output.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(self.fail(&output)),
        }
    }

    /// C9: the number of commits in `to` that are not in `from`.
    fn count(&self, at: Place, from: &str, to: &str) -> Result<u64, GitFailure> {
        let output = self.local(&self.calls.count(at, from, to)?)?;
        if output.code != Some(0) {
            return Err(self.fail(&output));
        }
        text(&output).trim().parse().map_err(|_| {
            GitFailure::Git("git printed something that is not a number of commits".to_string())
        })
    }

    /// C10.
    fn shallow(&self, at: Place) -> Result<bool, GitFailure> {
        let output = self.local(&self.calls.shallow(at)?)?;
        if output.code != Some(0) {
            return Err(self.fail(&output));
        }
        Ok(text(&output).trim() == "true")
    }

    /// C6: every value of `remote.origin.url`, each ended by a NUL (see [`origin_of`]).
    fn origin(&self, at: Place) -> Result<Origin, GitFailure> {
        let output = self.local(&self.calls.origin(at)?)?;
        match output.code {
            Some(0) => Ok(origin_of(&output.stdout)),
            Some(1) => Ok(Origin::Missing),
            Some(_)
                if output
                    .stderr_tail
                    .iter()
                    .any(|line| line.contains("not a git repository")) =>
            {
                Ok(Origin::NotARepository)
            }
            _ => Err(self.fail(&output)),
        }
    }
}

fn text(output: &GitOutput) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// What C6 said.
enum Origin {
    /// Exactly one value, which may be the address.
    Url(String),
    /// Not exactly one value, or an answer that is not the form git gives: never the address's.
    /// The text is what `CloneState::Elsewhere` shows as the origin.
    Other(String),
    Missing,
    NotARepository,
}

/// What `Elsewhere` shows for two or more values; the text starts with it so that a line that
/// `clean_line` cuts still says it.
pub(crate) const SEVERAL_VALUES: &str = "more than one address";
/// What `Elsewhere` shows for an answer that is not a list of NUL-ended values.
pub(crate) const NOT_A_LIST: &str = "an answer of git that is not a list of addresses";

/// How many values the text of `Elsewhere` names; the rest are counted.
const VALUES_SHOWN: usize = 3;

/// Reads C6's standard output on exit 0: a list of values, each followed by a NUL (`--get-all
/// -z`). Exactly one value is compared with the address by the caller; two or more (also the
/// same one twice), no NUL at all, and bytes after the last NUL are never the address's.
fn origin_of(stdout: &[u8]) -> Origin {
    let lossy = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let shown = |bytes: &[u8]| match clean_line(&lossy(bytes)) {
        text if text.is_empty() => "(empty)".to_string(),
        text => text,
    };
    let Some(body) = stdout.strip_suffix(&[0]) else {
        let text = clean_line(&lossy(stdout).replace('\0', "\\0"));
        return Origin::Other(if text.is_empty() {
            NOT_A_LIST.to_string()
        } else {
            format!("{NOT_A_LIST}: {text}")
        });
    };
    let values: Vec<&[u8]> = body.split(|byte| *byte == 0).collect();
    match values.as_slice() {
        [[]] => Origin::Other("(empty)".to_string()),
        [one] => Origin::Url(lossy(one)),
        many => {
            let named: Vec<String> = many.iter().take(VALUES_SHOWN).map(|v| shown(v)).collect();
            let rest = many.len().saturating_sub(VALUES_SHOWN);
            let more = if rest > 0 {
                format!(", and {rest} more")
            } else {
                String::new()
            };
            Origin::Other(format!(
                "{SEVERAL_VALUES} ({}): {}{more}",
                many.len(),
                named.join(", ")
            ))
        }
    }
}

/// What C5 said: the commit and branch of HEAD, and whether the clone looks changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Status {
    /// The commit of HEAD; `None` for a branch that has no commit yet.
    pub head: Option<String>,
    /// The branch HEAD is on; `None` when detached.
    pub branch: Option<String>,
    pub detached: bool,
    /// An entry of `status`, a text on standard error with an exit code of 0, or an answer that
    /// is as long as the runner keeps.
    pub tracked_changes: bool,
    /// The first line git printed on standard error, cleaned.
    pub said: Option<String>,
}

/// Reads the answer of C5 (`--porcelain=v2 --branch -z`): headers first, then one entry per record.
pub(crate) fn parse_status(output: &GitOutput) -> Status {
    let mut head = None;
    let mut branch = None;
    let mut detached = false;
    let mut entries = false;
    let mut fields = output.stdout.split(|byte| *byte == 0);
    while let Some(field) = fields.next() {
        if field.is_empty() {
            continue;
        }
        let Some(header) = field.strip_prefix(b"# ") else {
            entries = true;
            if field.starts_with(b"2 ") {
                // A rename or copy: the field after it is its old path, whatever it looks like.
                fields.next();
            }
            continue;
        };
        if let Some(oid) = header.strip_prefix(b"branch.oid ") {
            let oid = String::from_utf8_lossy(oid);
            head = Some(oid.trim().to_string()).filter(|oid| check_pin(oid).is_ok());
        } else if let Some(name) = header.strip_prefix(b"branch.head ") {
            if name == b"(detached)" {
                detached = true;
            } else {
                branch = Some(String::from_utf8_lossy(name).trim().to_string());
            }
        }
    }
    let said = output
        .stderr_tail
        .iter()
        .map(|line| clean_line(line))
        .find(|line| !line.is_empty());
    let cut = output.stdout.len() >= limits::GIT_MAX_OUTPUT_BYTES;
    Status {
        head,
        branch,
        detached,
        tracked_changes: entries || said.is_some() || cut,
        said,
    }
}

/// An operation of the user's own that is in progress, from six names in `.git` and no git call.
/// Any answer but "not there" counts as there.
pub(crate) fn operation_in(clone_dir: &Path) -> Option<Operation> {
    const NAMES: [(&str, Operation); 6] = [
        ("rebase-merge", Operation::Rebase),
        ("rebase-apply", Operation::Rebase),
        ("MERGE_HEAD", Operation::Merge),
        ("CHERRY_PICK_HEAD", Operation::CherryPick),
        ("REVERT_HEAD", Operation::Revert),
        ("BISECT_LOG", Operation::Bisect),
    ];
    let git = clone_dir.join(".git");
    for (name, operation) in NAMES {
        match fs::symlink_metadata(git.join(name)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => return Some(operation),
        }
    }
    None
}

enum Found {
    Absent,
    Broken,
    Repository,
}

fn unreadable(dir: &Path, error: &io::Error) -> GitFailure {
    GitFailure::Git(clean_line(&format!(
        "the clone directory {} cannot be read: {error}",
        dir.display()
    )))
}

/// Whether `dir` is absent, a real directory with a `.git` directory, or something else. Nothing
/// is followed: a link is not a clone.
fn find(dir: &Path) -> Result<Found, GitFailure> {
    match fs::symlink_metadata(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Found::Absent),
        Err(error) => Err(unreadable(dir, &error)),
        Ok(meta) if !meta.file_type().is_dir() => Ok(Found::Broken),
        Ok(_) => match fs::symlink_metadata(dir.join(".git")) {
            Ok(meta) if meta.file_type().is_dir() => Ok(Found::Repository),
            Ok(_) => Ok(Found::Broken),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Found::Broken),
            Err(error) => Err(unreadable(dir, &error)),
        },
    }
}

/// What `HEAD` was when the state was read, for the code that moves it.
#[derive(Debug, Clone)]
pub(crate) struct Seen {
    pub head: String,
    pub detached: bool,
    /// The first line git printed on standard error for C5, cleaned.
    pub said: Option<String>,
    pub flags: CloneFlags,
}

/// A state and what `clone` and `update` need beyond it.
#[derive(Debug, Clone)]
pub(crate) struct Read {
    pub state: CloneState,
    /// `None` for the states that stop an action (no clone, broken, elsewhere).
    pub seen: Option<Seen>,
}

impl Read {
    fn of(state: CloneState) -> Read {
        Read { state, seen: None }
    }
}

/// The flags that C5, the six names and C7 give. A detached HEAD that `before` saw at the same
/// commit keeps the verdict of C7 from then: a fetch can take away the ref of `noted` that held
/// it (`refs/noted/tip` is forced), and that is not a reason to think the person's commits are
/// unheld.
fn local_flags(
    ctx: &Ctx<'_>,
    status: &Status,
    head: &str,
    before: Option<&Seen>,
) -> Result<CloneFlags, GitFailure> {
    let mut flags = CloneFlags {
        tracked_changes: status.tracked_changes,
        operation: operation_in(&ctx.calls.clone_dir()),
        ..CloneFlags::default()
    };
    if status.detached {
        flags.head_on_no_ref = match before {
            Some(seen) if seen.detached && seen.head == head => seen.flags.head_on_no_ref,
            _ => !ctx.held(Place::Clone)?,
        };
    }
    Ok(flags)
}

fn no_commit() -> GitFailure {
    GitFailure::Git("the clone has no commit yet: HEAD is on a branch without commits".to_string())
}

/// C5, the six names and, for a detached HEAD, C7, again, after a call that took time.
pub(crate) fn recheck(ctx: &Ctx<'_>, before: &Seen) -> Result<Seen, GitFailure> {
    let status = ctx.status(Place::Clone)?;
    let head = status.head.clone().ok_or_else(no_commit)?;
    let mut flags = local_flags(ctx, &status, &head, Some(before))?;
    flags.shallow = before.flags.shallow;
    Ok(Seen {
        head,
        detached: status.detached,
        said: status.said,
        flags,
    })
}

/// The steps of `repositories.md` §7.1, in order: the directory, C6, C5, C2 / C8 / C9 with a pin,
/// C7 when HEAD is detached, C10, and the six names of an operation. `before` is an earlier read
/// of the same clone (see [`local_flags`]).
pub(crate) fn read_state(ctx: &Ctx<'_>, before: Option<&Seen>) -> Result<Read, GitFailure> {
    let dir = ctx.calls.clone_dir();
    match find(&dir)? {
        Found::Absent => return Ok(Read::of(CloneState::NoClone)),
        Found::Broken => return Ok(Read::of(CloneState::Broken)),
        Found::Repository => {}
    }
    let repo = ctx.repo();
    repo.kind()
        .map_err(|error| GitFailure::BadValue(format!("this address fails its check: {error}")))?;
    let expected = repo.clone_address().ok_or_else(|| {
        GitFailure::BadValue("this address fails its check; nothing was run".to_string())
    })?;
    match ctx.origin(Place::Clone)? {
        Origin::NotARepository => return Ok(Read::of(CloneState::Broken)),
        Origin::Missing => {
            return Ok(Read::of(CloneState::Elsewhere {
                origin: "(none)".to_string(),
                expected,
            }));
        }
        Origin::Other(origin) => return Ok(Read::of(CloneState::Elsewhere { origin, expected })),
        Origin::Url(origin) if origin != expected => {
            return Ok(Read::of(CloneState::Elsewhere { origin, expected }));
        }
        Origin::Url(_) => {}
    }
    let status = ctx.status(Place::Clone)?;
    let head = status.head.clone().ok_or_else(no_commit)?;
    enum Kind {
        NoPin,
        At(String),
        Ahead(String),
        Behind(String),
        Diverged(String),
        Missing(String),
    }
    let kind = match &ctx.t.pin {
        None => Kind::NoPin,
        Some(pin) => match ctx.resolve(Place::Clone, pin)? {
            None => Kind::Missing(pin.clone()),
            Some(id) if id == head => Kind::At(id),
            Some(id) if ctx.is_ancestor(Place::Clone, &id, &head)? => Kind::Ahead(id),
            Some(id) if ctx.is_ancestor(Place::Clone, &head, &id)? => Kind::Behind(id),
            Some(id) => Kind::Diverged(id),
        },
    };
    let by = match &kind {
        Kind::Ahead(pin) => ctx.count(Place::Clone, pin, &head)?,
        Kind::Behind(pin) => ctx.count(Place::Clone, &head, pin)?,
        _ => 0,
    };
    let mut flags = local_flags(ctx, &status, &head, before)?;
    flags.shallow = ctx.shallow(Place::Clone)?;
    let state = match kind {
        Kind::NoPin => CloneState::NoPin { flags },
        Kind::At(commit) => CloneState::AtPin {
            commit,
            branch: status.branch.clone(),
            flags,
        },
        Kind::Ahead(_) => CloneState::Ahead { by, flags },
        Kind::Behind(_) => CloneState::Behind { by, flags },
        Kind::Diverged(pin) => CloneState::Diverged {
            head: head.clone(),
            pin,
            flags,
        },
        Kind::Missing(pin) => CloneState::PinMissing { pin, flags },
    };
    Ok(Read {
        state,
        seen: Some(Seen {
            head,
            detached: status.detached,
            said: status.said,
            flags,
        }),
    })
}

/// The state of one clone on this device: local calls only, never the network.
///
/// A clone that does not exist runs no `git` at all, and does not run C0 either: the version is
/// checked by `clone` and `update`.
pub fn inspect(
    runner: &dyn GitRunner,
    store_dir: &Path,
    t: &Target,
    cancel: &Cancel,
) -> Result<CloneState, GitFailure> {
    let calls = Calls::new(store_dir, &t.item, &t.rid, Mode::Batch)?;
    let ctx = Ctx::new(runner, &calls, t, cancel);
    read_state(&ctx, None).map(|read| read.state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(stdout: &str, stderr: &[&str]) -> GitOutput {
        GitOutput {
            code: Some(0),
            stdout: stdout.as_bytes().to_vec(),
            stderr_tail: stderr.iter().map(|line| (*line).to_string()).collect(),
        }
    }

    const OID: &str = "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4";

    fn headers(head: &str) -> String {
        format!("# branch.oid {OID}\0# branch.head {head}\0")
    }

    #[test]
    fn headers_alone_are_a_clean_clone_on_a_branch() {
        let status = parse_status(&answer(
            &(headers("main") + "# branch.upstream origin/main\0# branch.ab +0 -0\0"),
            &[],
        ));
        assert_eq!(status.head.as_deref(), Some(OID));
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert!(!status.detached && !status.tracked_changes);
        assert_eq!(status.said, None);
    }

    #[test]
    fn a_detached_head_has_no_branch() {
        let status = parse_status(&answer(&headers("(detached)"), &[]));
        assert!(status.detached);
        assert_eq!(status.branch, None);
    }

    #[test]
    fn an_entry_and_the_second_field_of_a_rename_are_tracked_changes() {
        let entry = "1 .M N... 100644 100644 100644 aaaa bbbb f\0";
        assert!(parse_status(&answer(&(headers("main") + entry), &[])).tracked_changes);
        let rename = "2 R. N... 100644 100644 100644 aaaa bbbb R100 g\0f\0";
        assert!(parse_status(&answer(&(headers("main") + rename), &[])).tracked_changes);
    }

    #[test]
    fn a_line_on_standard_error_with_no_entry_is_tracked_changes_and_is_kept() {
        let status = parse_status(&answer(
            &headers("main"),
            &["", "sub/s.txt: Permission denied"],
        ));
        assert!(status.tracked_changes);
        assert_eq!(status.said.as_deref(), Some("sub/s.txt: Permission denied"));
    }

    #[test]
    fn the_old_path_of_a_rename_is_never_a_header() {
        let rename = "2 R. N... 100644 100644 100644 aaaa bbbb R100 g\0";
        let fake_oid = format!("# branch.oid {}", "0".repeat(40));
        let status = parse_status(&answer(&(headers("main") + rename + &fake_oid + "\0"), &[]));
        assert_eq!(status.head.as_deref(), Some(OID));
        assert!(status.tracked_changes);
        let status = parse_status(&answer(
            &(headers("main") + rename + "# branch.head (detached)\0"),
            &[],
        ));
        assert!(!status.detached);
        assert_eq!(status.branch.as_deref(), Some("main"));
        // Exactly one field is skipped: the field after the old path is read as any field.
        let status = parse_status(&answer(
            &(headers("main") + rename + "old\0# branch.head x\0"),
            &[],
        ));
        assert_eq!(status.branch.as_deref(), Some("x"));
    }

    #[test]
    fn an_answer_as_long_as_the_bound_is_tracked_changes() {
        // Headers and a header-like padding: no field of it is an entry, so only the length can
        // make it tracked changes. One byte less is a clean clone.
        let padded = |len: usize| {
            let mut out = answer(&(headers("main") + "# "), &[]);
            out.stdout.resize(len, b'x');
            parse_status(&out)
        };
        assert!(!padded(limits::GIT_MAX_OUTPUT_BYTES - 1).tracked_changes);
        assert!(padded(limits::GIT_MAX_OUTPUT_BYTES).tracked_changes);
    }

    #[test]
    fn an_unborn_branch_and_a_bad_id_have_no_head() {
        let unborn = "# branch.oid (initial)\0# branch.head main\0";
        assert_eq!(parse_status(&answer(unborn, &[])).head, None);
        let bad = "# branch.oid nonsense\0# branch.head main\0";
        assert_eq!(parse_status(&answer(bad, &[])).head, None);
    }

    #[test]
    fn the_six_names_of_an_operation_are_read_in_order() {
        let dir = std::env::temp_dir().join(format!("noted-git-op-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".git")).unwrap();
        assert_eq!(operation_in(&dir), None);
        for (name, want) in [
            ("BISECT_LOG", Operation::Bisect),
            ("REVERT_HEAD", Operation::Revert),
            ("CHERRY_PICK_HEAD", Operation::CherryPick),
            ("MERGE_HEAD", Operation::Merge),
            ("rebase-apply", Operation::Rebase),
            ("rebase-merge", Operation::Rebase),
        ] {
            fs::write(dir.join(".git").join(name), b"").unwrap();
            assert_eq!(operation_in(&dir), Some(want), "{name}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_name_that_cannot_be_asked_counts_as_present() {
        let dir = std::env::temp_dir().join(format!("noted-git-op2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // `.git` is a file: every name under it answers "not a directory", not "not found".
        fs::write(dir.join(".git"), b"").unwrap();
        assert_eq!(operation_in(&dir), Some(Operation::Rebase));
        fs::remove_dir_all(&dir).unwrap();
    }

    const ADDR: &str = "https://example.org/team/repo.git";
    const OTHER: &str = "https://example.invalid/other/repo.git";

    /// `Some(value)` for exactly one value, else `Err(text)` that `Elsewhere` would show.
    fn read_origin(stdout: &[u8]) -> Result<String, String> {
        match origin_of(stdout) {
            Origin::Url(value) => Ok(value),
            Origin::Other(text) => Err(text),
            Origin::Missing | Origin::NotARepository => panic!("origin_of says neither"),
        }
    }

    #[test]
    fn exactly_one_value_is_the_value_and_nothing_else_is() {
        assert_eq!(read_origin(format!("{ADDR}\0").as_bytes()), Ok(ADDR.into()));
        // A value that is not valid UTF-8 is read lossily and equals no address.
        assert_eq!(read_origin(b"\xff\0"), Ok("\u{fffd}".into()));
        for stdout in [
            format!("{ADDR}\0{OTHER}\0"),
            format!("{OTHER}\0{ADDR}\0"),
            format!("{ADDR}\0{ADDR}\0"),
            format!("{ADDR}\0\0"),
            "\0\0".to_string(),
            format!("{ADDR}\0{OTHER}\0{ADDR}\0{OTHER}\0{ADDR}\0"),
        ] {
            let Err(text) = read_origin(stdout.as_bytes()) else {
                panic!("{stdout:?} is not one value");
            };
            assert!(text.starts_with(SEVERAL_VALUES), "{text}");
        }
    }

    #[test]
    fn several_values_are_named_in_order_and_counted() {
        let text = read_origin(format!("{ADDR}\0{OTHER}\0").as_bytes()).unwrap_err();
        assert_eq!(text, format!("{SEVERAL_VALUES} (2): {ADDR}, {OTHER}"));
        let text = read_origin(format!("{OTHER}\0{ADDR}\0").as_bytes()).unwrap_err();
        assert_eq!(text, format!("{SEVERAL_VALUES} (2): {OTHER}, {ADDR}"));
        let text = read_origin(format!("{ADDR}\0{ADDR}\0").as_bytes()).unwrap_err();
        assert_eq!(text, format!("{SEVERAL_VALUES} (2): {ADDR}, {ADDR}"));
        let text = read_origin(b"a\0b\0c\0d\0e\0").unwrap_err();
        assert_eq!(text, format!("{SEVERAL_VALUES} (5): a, b, c, and 2 more"));
        let text = read_origin(b"\0\0").unwrap_err();
        assert_eq!(text, format!("{SEVERAL_VALUES} (2): (empty), (empty)"));
    }

    #[test]
    fn what_is_shown_of_several_values_is_clean_and_bounded() {
        let text = read_origin(b"a\x1b[31mred\x1b[0m\0b\x07\0").unwrap_err();
        assert_eq!(text, format!("{SEVERAL_VALUES} (2): ared, b"));
        let long = "x".repeat(100_000);
        let text = read_origin(format!("{long}\0{long}\0{long}\0{long}\0").as_bytes()).unwrap_err();
        assert!(
            text.starts_with(&format!("{SEVERAL_VALUES} (4): ")),
            "{}",
            &text[..60]
        );
        assert!(
            text.chars().count() < 1_000 && !text.contains('\n'),
            "{} characters",
            text.chars().count()
        );
        assert!(text.ends_with(", and 1 more"));
    }

    #[test]
    fn an_answer_that_is_not_a_list_of_values_is_never_the_address() {
        // No NUL at all (not what `-z` prints), bytes after the last NUL, nothing at all.
        for (stdout, shown) in [
            (ADDR.to_string(), format!("{NOT_A_LIST}: {ADDR}")),
            (format!("{ADDR}\0x"), format!("{NOT_A_LIST}: {ADDR}\\0x")),
            (format!("{ADDR}\n"), format!("{NOT_A_LIST}: {ADDR}")),
            (String::new(), NOT_A_LIST.to_string()),
        ] {
            assert_eq!(read_origin(stdout.as_bytes()), Err(shown), "{stdout:?}");
        }
    }

    #[test]
    fn one_empty_value_is_a_value_and_not_the_address() {
        assert_eq!(read_origin(b"\0"), Err("(empty)".to_string()));
    }
}
