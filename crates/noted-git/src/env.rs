//! The environment of a call, the options of every call (`HARDEN`) and the builders of the
//! eleven calls C0 to C10 (`docs/DESIGN.md` §5.8 rules 1 to 5, `repositories.md` §6.3 and §6.4).
//!
//! Nothing here starts a process or reads a file: a builder returns a [`GitCall`], and [`audit`]
//! checks that a call is one that the builders could have made, or a stricter one, and nothing else.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use noted_core::ItemId;
use noted_core::config::STATE_DIR;
use noted_core::limits;
use noted_core::repository::{Repository, check_pin, check_ref, clone_dir_name};

use crate::{CallKind, GitArg, GitCall, GitFailure, Mode, SizeWatch};

const REPOS_DIR: &str = "repos";

/// The `-c key=value` pairs that every call carries after the global `--git-dir` and
/// `--work-tree` (no `filter.*` key is among them on purpose: Q49). `fetch.fsckObjects` is there
/// beside `transfer.fsckObjects` because a configured `fetch.fsckObjects = false` beats the
/// latter on a fetch and a clone.
pub const HARDEN: [&str; 12] = [
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    "core.askPass=",
    "submodule.recurse=false",
    "transfer.fsckObjects=true",
    "fetch.fsckObjects=true",
    "gc.auto=0",
    "maintenance.auto=false",
    "advice.detachedHead=false",
    "color.ui=never",
    "http.lowSpeedLimit=1000",
    "http.lowSpeedTime=60",
];

/// The variables copied from the caller's environment when they are present, and no others.
const COPIED: [&str; 17] = [
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "SSH_AUTH_SOCK",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

/// The variables `noted` sets in batch mode only; the five it sets in both modes and
/// `GIT_SSH_COMMAND`, which it sets in both differently, are those of [`command_env`].
const SET_BATCH: [&str; 4] = [
    "GIT_TERMINAL_PROMPT",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GCM_INTERACTIVE",
];

const SSH_BATCH: &str =
    "ssh -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=15 -o ServerAliveCountMax=4";
const SSH_INTERACTIVE: &str =
    "ssh -o ConnectTimeout=20 -o ServerAliveInterval=15 -o ServerAliveCountMax=4";

const ALLOW_PROTOCOL: &str = "http:https:ssh";

/// The whole environment of a child, built from nothing: the allow-listed variables that
/// `lookup` finds, then the ones `noted` sets. `state_dir` is `STORE/.noted`, the directory that
/// holds `repos/` (`GIT_CEILING_DIRECTORIES`).
pub fn command_env(
    mode: Mode,
    state_dir: &Path,
    lookup: &dyn Fn(&str) -> Option<OsString>,
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = Vec::new();
    for name in COPIED {
        if let Some(value) = lookup(name) {
            env.push((OsString::from(name), value));
        }
    }
    let mut set = |name: &str, value: OsString| env.push((OsString::from(name), value));
    set("GIT_ALLOW_PROTOCOL", OsString::from(ALLOW_PROTOCOL));
    set("LC_ALL", OsString::from("C"));
    set("GIT_OPTIONAL_LOCKS", OsString::from("0"));
    set("GIT_LFS_SKIP_SMUDGE", OsString::from("1"));
    set("GIT_CEILING_DIRECTORIES", state_dir.as_os_str().to_owned());
    match mode {
        Mode::Batch => {
            set("GIT_TERMINAL_PROMPT", OsString::from("0"));
            set("GIT_ASKPASS", OsString::new());
            set("SSH_ASKPASS", OsString::new());
            set("GCM_INTERACTIVE", OsString::from("never"));
            set("GIT_SSH_COMMAND", OsString::from(SSH_BATCH));
        }
        Mode::Interactive => set("GIT_SSH_COMMAND", OsString::from(SSH_INTERACTIVE)),
    }
    env
}

/// [`command_env`] over the environment of this process.
pub fn process_env(mode: Mode, state_dir: &Path) -> Vec<(OsString, OsString)> {
    command_env(mode, state_dir, &|name| std::env::var_os(name))
}

/// Which directory of a clone a call works in: the final one or the `.new-` one being made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// `STORE/.noted/repos/ITEMID-RID`.
    Clone,
    /// `STORE/.noted/repos/.new-ITEMID-RID`.
    New,
}

/// What C3 fetches: a branch first, a tag when there is no such branch, the default branch when
/// the resource has no reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipSource<'a> {
    /// `+refs/heads/REF:refs/noted/tip`.
    Branch(&'a str),
    /// `+refs/tags/REF:refs/noted/tip`.
    Tag(&'a str),
    /// `+HEAD:refs/noted/tip`.
    Head,
}

/// The builders of the calls C0 to C10 for one clone (`ITEMID-RID`) of one store.
#[derive(Debug, Clone)]
pub struct Calls {
    repos: PathBuf,
    name: String,
    mode: Mode,
    batch_env: Vec<(OsString, OsString)>,
    net_env: Vec<(OsString, OsString)>,
}

impl Calls {
    /// Builders for the clone of resource `rid` of `item`, with the environment of this process.
    /// `mode` is the mode of the network calls (C1, C3, C3b); every other call is batch.
    pub fn new(
        store_dir: &Path,
        item: &ItemId,
        rid: &str,
        mode: Mode,
    ) -> Result<Calls, GitFailure> {
        Calls::with_lookup(store_dir, item, rid, mode, &|name| std::env::var_os(name))
    }

    /// [`Calls::new`] over an explicit environment, for tests.
    pub fn with_lookup(
        store_dir: &Path,
        item: &ItemId,
        rid: &str,
        mode: Mode,
        lookup: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Calls, GitFailure> {
        let name = clone_dir_name(item, rid).ok_or_else(|| {
            GitFailure::BadValue(
                "a resource id has six letters or digits; nothing was run".to_string(),
            )
        })?;
        let store_dir = std::path::absolute(store_dir).map_err(|_| {
            GitFailure::BadValue(
                "the store directory has no absolute path; nothing was run".to_string(),
            )
        })?;
        let state_dir = store_dir.join(STATE_DIR);
        Ok(Calls {
            repos: state_dir.join(REPOS_DIR),
            name,
            mode,
            batch_env: command_env(Mode::Batch, &state_dir, lookup),
            net_env: command_env(mode, &state_dir, lookup),
        })
    }

    /// `STORE/.noted/repos`, the working directory of every call.
    pub fn repos_dir(&self) -> &Path {
        &self.repos
    }

    /// `STORE/.noted/repos/ITEMID-RID`.
    pub fn clone_dir(&self) -> PathBuf {
        self.repos.join(&self.name)
    }

    /// `STORE/.noted/repos/.new-ITEMID-RID`.
    pub fn new_dir(&self) -> PathBuf {
        self.repos.join(format!(".new-{}", self.name))
    }

    /// `STORE/.noted/repos/.lock-ITEMID-RID`.
    pub fn lock_path(&self) -> PathBuf {
        self.repos.join(format!(".lock-{}", self.name))
    }

    fn dir_of(&self, at: Place) -> PathBuf {
        match at {
            Place::Clone => self.clone_dir(),
            Place::New => self.new_dir(),
        }
    }

    fn call(&self, kind: CallKind, args: Vec<GitArg>, network: bool) -> GitCall {
        let mode = if network { self.mode } else { Mode::Batch };
        GitCall {
            kind,
            args,
            dir: self.repos.clone(),
            env: if network && mode == Mode::Interactive {
                self.net_env.clone()
            } else {
                self.batch_env.clone()
            },
            mode,
            timeout: timeout_of(kind, mode),
            size_watch: None,
        }
    }

    /// `G(X)` and `HARDEN`: what every call but C0 and C1 starts with.
    fn start(&self, at: Place) -> Result<Vec<GitArg>, GitFailure> {
        let dir = self.dir_of(at);
        let mut args = vec![
            GitArg::path("--git-dir=", &dir, "/.git")?,
            GitArg::path("--work-tree=", &dir, "")?,
        ];
        args.extend(harden());
        Ok(args)
    }

    /// C0: `--version`.
    pub fn version(&self) -> GitCall {
        self.call(CallKind::Version, vec![GitArg::flag("--version")], false)
    }

    /// C1: clone the address of `repo` into the `.new-` directory, on its branch or tag if it has
    /// one. `git` gets `clone_address()`, never the stored address. The size watch is set in batch
    /// mode only: `max_bytes` (`--max-size`, from 1 byte up to `limits::CLONE_MAX_SIZE_CEILING`)
    /// or `limits::CLONE_MAX_BYTES`; any other `max_bytes` is a `BadValue` and nothing is built.
    pub fn clone_new(
        &self,
        repo: &Repository<'_>,
        depth: Option<u32>,
        max_bytes: Option<u64>,
    ) -> Result<GitCall, GitFailure> {
        if max_bytes.is_some_and(|bytes| !size_bound_is_allowed(bytes)) {
            return Err(GitFailure::BadValue(
                "a size limit is from 1 byte up to 64 GiB".to_string(),
            ));
        }
        if let Err(error) = repo.kind() {
            return Err(GitFailure::BadValue(format!(
                "this address fails its check: {error}"
            )));
        }
        let address = repo.clone_address().ok_or_else(|| {
            GitFailure::BadValue("this address fails its check; nothing was run".to_string())
        })?;
        let mut args = harden();
        args.extend([
            GitArg::flag("clone"),
            GitArg::flag("--no-recurse-submodules"),
            GitArg::flag("--template="),
            GitArg::flag("--origin=origin"),
            GitArg::flag("--progress"),
        ]);
        if let Some(git_ref) = repo.git_ref {
            checked_ref(git_ref)?;
            args.push(GitArg::joined("--branch=", git_ref, "")?);
        }
        if let Some(depth) = depth {
            if depth == 0 {
                return Err(GitFailure::BadValue(
                    "a depth is a number of commits from 1 up".to_string(),
                ));
            }
            args.push(GitArg::joined("--depth=", &depth.to_string(), "")?);
        }
        args.push(GitArg::flag("--"));
        args.push(GitArg::value(&address)?);
        args.push(GitArg::path("", &self.new_dir(), "")?);
        let mut call = self.call(CallKind::Clone, args, true);
        if call.mode == Mode::Batch {
            call.size_watch = Some(SizeWatch {
                dir: self.new_dir(),
                max_bytes: max_bytes.unwrap_or(limits::CLONE_MAX_BYTES),
            });
        }
        Ok(call)
    }

    /// C2: does the clone have `commit` (an id, `HEAD`, `refs/noted/tip` or `refs/noted/pin`).
    pub fn has_commit(&self, at: Place, commit: &str) -> Result<GitCall, GitFailure> {
        let mut args = self.start(at)?;
        args.extend(["rev-parse", "--verify", "--quiet", "--end-of-options"].map(GitArg::flag));
        args.push(commit_arg("", commit, "^{commit}")?);
        Ok(self.call(CallKind::HasCommit, args, false))
    }

    /// C3: fetch the tip of `source` into `refs/noted/tip`.
    pub fn fetch_tip(&self, at: Place, source: TipSource<'_>) -> Result<GitCall, GitFailure> {
        let spec = match source {
            TipSource::Branch(git_ref) => {
                checked_ref(git_ref)?;
                GitArg::joined("+refs/heads/", git_ref, ":refs/noted/tip")?
            }
            TipSource::Tag(git_ref) => {
                checked_ref(git_ref)?;
                GitArg::joined("+refs/tags/", git_ref, ":refs/noted/tip")?
            }
            TipSource::Head => GitArg::flag("+HEAD:refs/noted/tip"),
        };
        self.fetch(at, CallKind::FetchTip, spec)
    }

    /// C3b: fetch the commit `pin` by id into `refs/noted/pin`.
    pub fn fetch_commit(&self, at: Place, pin: &str) -> Result<GitCall, GitFailure> {
        check_pin(pin)
            .map_err(|error| GitFailure::BadValue(format!("this pin fails its check: {error}")))?;
        let spec = GitArg::joined("+", pin, ":refs/noted/pin")?;
        self.fetch(at, CallKind::FetchCommit, spec)
    }

    fn fetch(&self, at: Place, kind: CallKind, spec: GitArg) -> Result<GitCall, GitFailure> {
        let mut args = self.start(at)?;
        args.extend(
            [
                "fetch",
                "--no-recurse-submodules",
                "--no-tags",
                "--refmap=",
                "--progress",
                "--",
                "origin",
            ]
            .map(GitArg::flag),
        );
        args.push(spec);
        Ok(self.call(kind, args, true))
    }

    /// C4: move HEAD, detached, to `commit`; git refuses to overwrite an ignored file.
    pub fn switch(&self, at: Place, commit: &str) -> Result<GitCall, GitFailure> {
        let mut args = self.start(at)?;
        args.extend(
            [
                "switch",
                "--quiet",
                "--detach",
                "--no-recurse-submodules",
                "--no-overwrite-ignore",
                "--",
            ]
            .map(GitArg::flag),
        );
        args.push(commit_arg("", commit, "^{commit}")?);
        Ok(self.call(CallKind::Switch, args, false))
    }

    /// C5: `status` as one answer: commit, branch, tracked changes.
    pub fn status(&self, at: Place) -> Result<GitCall, GitFailure> {
        self.constant(
            at,
            CallKind::State,
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=no",
                "--ignore-submodules=all",
            ],
        )
    }

    /// C6: read every `remote.origin.url` of the clone, the only `config` call and a read. It is
    /// `--get-all`, not `--get`: `--get` prints the last value while `fetch origin` uses the
    /// first, so a clone with more than one value is not the address's, whatever its last value
    /// says. It is `--includes` because `--local` alone reads `.git/config` with its `include`
    /// and `includeIf` lines off, while `fetch` follows them: an included value comes in its
    /// place in the file. With `-z` each value ends in a NUL, so one value is the bytes that
    /// `--get -z` gave.
    pub fn origin(&self, at: Place) -> Result<GitCall, GitFailure> {
        self.constant(
            at,
            CallKind::Origin,
            &[
                "config",
                "--local",
                "--includes",
                "--get-all",
                "-z",
                "remote.origin.url",
            ],
        )
    }

    /// C7: a ref that a person or `noted` keeps that holds HEAD, if there is one.
    pub fn orphan(&self, at: Place) -> Result<GitCall, GitFailure> {
        self.constant(
            at,
            CallKind::Orphan,
            &[
                "for-each-ref",
                "--contains=HEAD",
                "--count=1",
                "--format=%(refname)",
                "refs/heads",
                "refs/tags",
                "refs/remotes",
                "refs/noted",
            ],
        )
    }

    /// C8: is `ancestor` an ancestor of `descendant` (exit 0 yes, 1 no).
    pub fn ancestor(
        &self,
        at: Place,
        ancestor: &str,
        descendant: &str,
    ) -> Result<GitCall, GitFailure> {
        let mut args = self.start(at)?;
        args.extend(["merge-base", "--is-ancestor"].map(GitArg::flag));
        args.push(commit_arg("", ancestor, "")?);
        args.push(commit_arg("", descendant, "")?);
        Ok(self.call(CallKind::Ancestor, args, false))
    }

    /// C9: the number of commits in `to` that are not in `from` (`rev-list --count FROM..TO`).
    pub fn count(&self, at: Place, from: &str, to: &str) -> Result<GitCall, GitFailure> {
        let mut args = self.start(at)?;
        args.extend(["rev-list", "--count"].map(GitArg::flag));
        // `to` is checked by the second call, `from` by the first.
        commit_arg("", to, "")?;
        args.push(commit_arg("", from, &format!("..{to}"))?);
        Ok(self.call(CallKind::Count, args, false))
    }

    /// C10: is the clone shallow.
    pub fn shallow(&self, at: Place) -> Result<GitCall, GitFailure> {
        self.constant(
            at,
            CallKind::Shallow,
            &["rev-parse", "--is-shallow-repository"],
        )
    }

    fn constant(
        &self,
        at: Place,
        kind: CallKind,
        words: &[&'static str],
    ) -> Result<GitCall, GitFailure> {
        let mut args = self.start(at)?;
        args.extend(words.iter().copied().map(GitArg::flag));
        Ok(self.call(kind, args, false))
    }
}

fn harden() -> Vec<GitArg> {
    HARDEN
        .iter()
        .flat_map(|option| [GitArg::flag("-c"), GitArg::flag(option)])
        .collect()
}

fn timeout_of(kind: CallKind, mode: Mode) -> Duration {
    if mode == Mode::Interactive {
        return Duration::ZERO;
    }
    match kind {
        CallKind::Clone => limits::GIT_CLONE_TIMEOUT,
        CallKind::FetchTip | CallKind::FetchCommit => limits::GIT_FETCH_TIMEOUT,
        _ => limits::GIT_LOCAL_TIMEOUT,
    }
}

fn checked_ref(git_ref: &str) -> Result<(), GitFailure> {
    check_ref(git_ref)
        .map_err(|error| GitFailure::BadValue(format!("this reference fails its check: {error}")))
}

fn is_named_commit(commit: &str) -> bool {
    matches!(commit, "HEAD" | "refs/noted/tip" | "refs/noted/pin") || check_pin(commit).is_ok()
}

/// A commit for C2, C4, C8 and C9: a full id of 40 or 64 lower-case hex digits, or `HEAD`, or one of
/// `noted`'s two refs; then the second check of [`GitArg::joined`].
fn commit_arg(prefix: &str, commit: &str, suffix: &str) -> Result<GitArg, GitFailure> {
    if !is_named_commit(commit) {
        return Err(GitFailure::BadValue(
            "a commit is a full id of 40 or 64 lower-case hexadecimal digits; nothing was run"
                .to_string(),
        ));
    }
    GitArg::joined(prefix, commit, suffix)
}

fn is_hex_id(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64)
        && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Checks that `call` is one that [`Calls`] could have built, or a stricter one, and nothing
/// else; the message names the first rule that fails. `FakeGit` and `RealGit` run it on every call.
///
/// * the working directory is `STORE/.noted/repos` and `GIT_CEILING_DIRECTORIES` is `STORE/.noted`
///   (C0 is the one call whose directory is not looked at: `git --version` reads no repository);
/// * the environment is exactly what [`command_env`] gives for the call's mode: the seventeen
///   copied names with any value, once each, and every variable `noted` sets with its own value;
/// * the mode is interactive only for C1, C3 and C3b; the time limit is the one `Calls` sets, or
///   shorter, and none for an interactive call; the size watch is on a batch C1 only, on its
///   target, from 1 byte up to `limits::CLONE_MAX_SIZE_CEILING` (`--max-size` may raise the
///   default `limits::CLONE_MAX_BYTES` that far);
/// * `G(X)` with `X` directly under the working directory and named `ITEMID-RID` (C1's target
///   `.new-ITEMID-RID`), the `HARDEN` list, the subcommand and its operands (`--` before every
///   positional that has one).
pub fn audit(call: &GitCall) -> Result<(), String> {
    let state_dir = audit_place(call)?;
    audit_env(call, state_dir)?;
    audit_run(call)?;
    let args = call.args_lossy();
    if call.kind == CallKind::Version {
        return if args == ["--version"] {
            Ok(())
        } else {
            Err("C0 is `--version` and nothing else".to_string())
        };
    }
    let mut rest: &[String] = &args;
    if call.kind != CallKind::Clone {
        let [git_dir, work_tree, tail @ ..] = rest else {
            return Err("a call starts with --git-dir and --work-tree".to_string());
        };
        let Some(dir) = work_tree.strip_prefix("--work-tree=") else {
            return Err("the second argument is not --work-tree=X".to_string());
        };
        if *git_dir != format!("--git-dir={dir}/.git") {
            return Err("--git-dir is not X/.git".to_string());
        }
        let dir = Path::new(dir);
        let named = dir
            .file_name()
            .is_some_and(|name| is_clone_dir_name(&name.to_string_lossy()));
        if dir.parent() != Some(call.dir.as_path()) || !named {
            return Err(
                "X is not ITEMID-RID or .new-ITEMID-RID directly under the working directory"
                    .to_string(),
            );
        }
        rest = tail;
    }
    let want: Vec<String> = harden()
        .iter()
        .map(|a| a.as_os_str().to_string_lossy().into_owned())
        .collect();
    let Some(after) = rest.strip_prefix(want.as_slice()) else {
        return Err("the HARDEN options are missing or changed".to_string());
    };
    let words: Vec<&str> = after.iter().map(String::as_str).collect();
    let kind_ok = match (call.kind, words.as_slice()) {
        (
            CallKind::Clone,
            [
                "clone",
                "--no-recurse-submodules",
                "--template=",
                "--origin=origin",
                "--progress",
                tail @ ..,
            ],
        ) => match audit_clone(tail, &call.dir) {
            Some(target) => return audit_clone_watch(call, &target),
            None => false,
        },
        (
            CallKind::HasCommit,
            [
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                commit,
            ],
        ) => commit
            .strip_suffix("^{commit}")
            .is_some_and(is_named_commit),
        (
            CallKind::FetchTip,
            [
                "fetch",
                "--no-recurse-submodules",
                "--no-tags",
                "--refmap=",
                "--progress",
                "--",
                "origin",
                spec,
            ],
        ) => audit_tip(spec),
        (
            CallKind::FetchCommit,
            [
                "fetch",
                "--no-recurse-submodules",
                "--no-tags",
                "--refmap=",
                "--progress",
                "--",
                "origin",
                spec,
            ],
        ) => spec
            .strip_prefix('+')
            .and_then(|spec| spec.strip_suffix(":refs/noted/pin"))
            .is_some_and(is_hex_id),
        (
            CallKind::Switch,
            [
                "switch",
                "--quiet",
                "--detach",
                "--no-recurse-submodules",
                "--no-overwrite-ignore",
                "--",
                commit,
            ],
        ) => commit
            .strip_suffix("^{commit}")
            .is_some_and(is_named_commit),
        (
            CallKind::State,
            [
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=no",
                "--ignore-submodules=all",
            ],
        ) => true,
        (
            CallKind::Origin,
            [
                "config",
                "--local",
                "--includes",
                "--get-all",
                "-z",
                "remote.origin.url",
            ],
        ) => true,
        (
            CallKind::Orphan,
            [
                "for-each-ref",
                "--contains=HEAD",
                "--count=1",
                "--format=%(refname)",
                "refs/heads",
                "refs/tags",
                "refs/remotes",
                "refs/noted",
            ],
        ) => true,
        (CallKind::Ancestor, ["merge-base", "--is-ancestor", a, b]) => {
            is_named_commit(a) && is_named_commit(b)
        }
        (CallKind::Count, ["rev-list", "--count", range]) => range
            .split_once("..")
            .is_some_and(|(a, b)| is_named_commit(a) && is_named_commit(b)),
        (CallKind::Shallow, ["rev-parse", "--is-shallow-repository"]) => true,
        _ => false,
    };
    if kind_ok {
        Ok(())
    } else {
        Err(format!(
            "the arguments are not those of {:?} (C0 to C10)",
            call.kind
        ))
    }
}

/// The target of C1's arguments after `--progress`, when they are those of `Calls::clone_new`.
fn audit_clone(tail: &[&str], dir: &Path) -> Option<PathBuf> {
    let mut rest = tail;
    if let [first, others @ ..] = rest
        && let Some(branch) = first.strip_prefix("--branch=")
    {
        if branch.is_empty() || branch.starts_with('-') {
            return None;
        }
        rest = others;
    }
    if let [first, others @ ..] = rest
        && let Some(depth) = first.strip_prefix("--depth=")
    {
        if depth.is_empty() || !depth.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        rest = others;
    }
    let ["--", address, target] = rest else {
        return None;
    };
    let target = Path::new(target);
    let new_name = target.file_name().is_some_and(|name| {
        name.to_string_lossy()
            .strip_prefix(".new-")
            .is_some_and(is_clone_name)
    });
    (!address.is_empty() && !address.starts_with('-') && target.parent() == Some(dir) && new_name)
        .then(|| target.to_path_buf())
}

/// The size at which a clone is stopped: at least one byte, at most what `--max-size` may raise it
/// to. `Calls::clone_new` builds no other and `audit` passes no other.
fn size_bound_is_allowed(max_bytes: u64) -> bool {
    (1..=limits::CLONE_MAX_SIZE_CEILING).contains(&max_bytes)
}

/// The size watch of C1: on a batch clone, on its target, within the limit; none otherwise.
fn audit_clone_watch(call: &GitCall, target: &Path) -> Result<(), String> {
    match (&call.size_watch, call.mode) {
        (None, Mode::Interactive) => Ok(()),
        (None, Mode::Batch) => Err("a batch clone has a size watch".to_string()),
        (Some(_), Mode::Interactive) => Err("an interactive clone has no size watch".to_string()),
        (Some(watch), Mode::Batch) => {
            if watch.dir != target {
                Err("the size watch is not on the directory that the clone makes".to_string())
            } else if !size_bound_is_allowed(watch.max_bytes) {
                Err(
                    "the size watch is not from 1 byte up to limits::CLONE_MAX_SIZE_CEILING"
                        .to_string(),
                )
            } else {
                Ok(())
            }
        }
    }
}

/// `ITEMID-RID`, the name of a clone's directory as [`clone_dir_name`] makes it.
fn is_clone_name(name: &str) -> bool {
    name.split_once('-').is_some_and(|(item, rid)| {
        item.parse::<ItemId>()
            .ok()
            .and_then(|item| clone_dir_name(&item, rid))
            .is_some_and(|made| made == name)
    })
}

/// `ITEMID-RID` or `.new-ITEMID-RID`, the two directories `Calls` works in.
fn is_clone_dir_name(name: &str) -> bool {
    is_clone_name(name) || name.strip_prefix(".new-").is_some_and(is_clone_name)
}

/// The directory of the call must be `STORE/.noted/repos` and `GIT_CEILING_DIRECTORIES` its
/// parent, `STORE/.noted`; returns the latter. C0 is exempt from the first (not from the second:
/// the ceiling must still be a `.noted` directory), because `git --version` reads no repository.
fn audit_place(call: &GitCall) -> Result<&Path, String> {
    let Some(ceiling) = call.env_value("GIT_CEILING_DIRECTORIES") else {
        return Err("GIT_CEILING_DIRECTORIES is not set".to_string());
    };
    let ceiling = Path::new(ceiling);
    if !ceiling.is_absolute() || ceiling.file_name() != Some(OsStr::new(STATE_DIR)) {
        return Err("GIT_CEILING_DIRECTORIES is not STORE/.noted".to_string());
    }
    if call.kind != CallKind::Version
        && (!call.dir.is_absolute()
            || call.dir.file_name() != Some(OsStr::new(REPOS_DIR))
            || call.dir.parent() != Some(ceiling))
    {
        return Err(
            "the working directory is not STORE/.noted/repos, or GIT_CEILING_DIRECTORIES is not its parent"
                .to_string(),
        );
    }
    Ok(ceiling)
}

/// The environment is what [`command_env`] gives for the mode of the call, the copied names
/// excepted, which keep whatever value they have; no name is held twice.
fn audit_env(call: &GitCall, state_dir: &Path) -> Result<(), String> {
    for (at, (name, _)) in call.env.iter().enumerate() {
        if call.env[..at].iter().any(|(other, _)| other == name) {
            return Err(format!(
                "the environment holds {} twice",
                name.to_string_lossy()
            ));
        }
    }
    let want = command_env(call.mode, state_dir, &|name| {
        call.env_value(name).map(OsStr::to_os_string)
    });
    for (name, value) in &call.env {
        let text = name.to_string_lossy();
        let Some((_, expected)) = want.iter().find(|(other, _)| other == name) else {
            return Err(
                if call.mode == Mode::Interactive && SET_BATCH.contains(&text.as_ref()) {
                    format!("{text} is set in batch mode only")
                } else {
                    format!("the environment holds {text}, which is not on the list")
                },
            );
        };
        if !COPIED.contains(&text.as_ref()) && value != expected {
            return Err(format!(
                "{text} is not {:?}, the value that noted sets",
                expected.to_string_lossy()
            ));
        }
    }
    for (name, _) in &want {
        if !call.env.iter().any(|(other, _)| other == name) {
            return Err(format!("{} is not set", name.to_string_lossy()));
        }
    }
    Ok(())
}

/// The mode, the time limit and (for everything but C1) the absence of a size watch.
fn audit_run(call: &GitCall) -> Result<(), String> {
    let network = matches!(
        call.kind,
        CallKind::Clone | CallKind::FetchTip | CallKind::FetchCommit
    );
    if call.mode == Mode::Interactive && !network {
        return Err("only C1, C3 and C3b are interactive".to_string());
    }
    match call.mode {
        Mode::Batch if call.timeout.is_zero() => {
            return Err("a batch call has a time limit".to_string());
        }
        Mode::Batch if call.timeout > timeout_of(call.kind, Mode::Batch) => {
            return Err("the time limit is longer than the one noted sets".to_string());
        }
        Mode::Interactive if !call.timeout.is_zero() => {
            return Err("an interactive call has no time limit".to_string());
        }
        _ => {}
    }
    if call.kind != CallKind::Clone && call.size_watch.is_some() {
        return Err("only C1 has a size watch".to_string());
    }
    Ok(())
}

fn audit_tip(spec: &str) -> bool {
    let Some(spec) = spec.strip_suffix(":refs/noted/tip") else {
        return false;
    };
    if spec == "+HEAD" {
        return true;
    }
    spec.strip_prefix("+refs/heads/")
        .or_else(|| spec.strip_prefix("+refs/tags/"))
        .is_some_and(|name| !name.is_empty() && !name.starts_with('-'))
}
