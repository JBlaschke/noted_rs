//! The environment of a call, the options of every call (`HARDEN`) and the builders of the
//! eleven calls C0 to C10 (`docs/DESIGN.md` §5.8 rules 1 to 5, `repositories.md` §6.3 and §6.4).
//!
//! Nothing here starts a process or reads a file: a builder returns a [`GitCall`], and [`audit`]
//! checks that a call is one of the eleven and nothing else.

use std::ffi::OsString;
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

/// The variables `noted` sets itself, whatever the mode.
const SET_ALWAYS: [&str; 5] = [
    "GIT_ALLOW_PROTOCOL",
    "LC_ALL",
    "GIT_OPTIONAL_LOCKS",
    "GIT_LFS_SKIP_SMUDGE",
    "GIT_CEILING_DIRECTORIES",
];

/// The variables `noted` sets in batch mode only (`GIT_SSH_COMMAND` is set in both, differently).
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
    /// mode only: `max_bytes` (`--max-size`) or `limits::CLONE_MAX_BYTES`.
    pub fn clone_new(
        &self,
        repo: &Repository<'_>,
        depth: Option<u32>,
        max_bytes: Option<u64>,
    ) -> Result<GitCall, GitFailure> {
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

    /// C6: read `remote.origin.url`, the only `config` call and a read.
    pub fn origin(&self, at: Place) -> Result<GitCall, GitFailure> {
        self.constant(
            at,
            CallKind::Origin,
            &["config", "--local", "--get", "-z", "remote.origin.url"],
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

/// Checks that `call` is one of C0 to C10 and nothing else, as built here: the working directory,
/// `G(X)`, the `HARDEN` list, the subcommand and its operands (`--` before every positional that
/// has one), and an environment that holds no variable outside the lists above. The message
/// names the first rule that fails. `FakeGit` runs it on every call it records.
pub fn audit(call: &GitCall) -> Result<(), String> {
    for (name, value) in &call.env {
        let name = name.to_string_lossy();
        let known = COPIED.contains(&name.as_ref())
            || SET_ALWAYS.contains(&name.as_ref())
            || SET_BATCH.contains(&name.as_ref())
            || name == "GIT_SSH_COMMAND";
        if !known {
            return Err(format!(
                "the environment holds {name}, which is not on the list"
            ));
        }
        if name == "GIT_ALLOW_PROTOCOL" && value != ALLOW_PROTOCOL {
            return Err("GIT_ALLOW_PROTOCOL is not http:https:ssh".to_string());
        }
    }
    if call.env_value("GIT_ALLOW_PROTOCOL").is_none() {
        return Err("GIT_ALLOW_PROTOCOL is not set".to_string());
    }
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
        let name = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        if dir.parent() != Some(call.dir.as_path())
            || name.is_none_or(|name| name.is_empty() || name.starts_with('-'))
        {
            return Err("X is not a directory directly under the working directory".to_string());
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
        ) => audit_clone(tail, &call.dir),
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
        (CallKind::Origin, ["config", "--local", "--get", "-z", "remote.origin.url"]) => true,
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

fn audit_clone(tail: &[&str], dir: &Path) -> bool {
    let mut rest = tail;
    if let [first, others @ ..] = rest
        && let Some(branch) = first.strip_prefix("--branch=")
    {
        if branch.is_empty() || branch.starts_with('-') {
            return false;
        }
        rest = others;
    }
    if let [first, others @ ..] = rest
        && let Some(depth) = first.strip_prefix("--depth=")
    {
        if depth.is_empty() || !depth.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        rest = others;
    }
    let ["--", address, target] = rest else {
        return false;
    };
    let target = Path::new(target);
    !address.is_empty()
        && !address.starts_with('-')
        && target.parent() == Some(dir)
        && target
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(".new-"))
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
