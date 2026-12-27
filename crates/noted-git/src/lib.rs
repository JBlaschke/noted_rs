#![forbid(unsafe_code)]
//! The only code of `noted` that starts `git` (`docs/DESIGN.md` §5.8, `docs/work/repositories.md`).
//!
//! A call is an argument vector, never a shell string; the environment of a call is built from
//! nothing; every line that git prints goes through [`clean_line`] before anyone sees it. The
//! runner that starts a process is [`RealGit`], the one that tests use is [`FakeGit`].

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use noted_core::ops::OpError;
use noted_core::{Hash, ItemId};

pub mod clone;
pub mod env;
pub mod fake;
pub mod inspect;
pub mod real;
pub mod text;
pub mod update;

pub use clone::clone_repository;
pub use env::{Calls, Place, TipSource, audit, command_env, process_env};
pub use fake::{FakeAnswer, FakeGit};
pub use inspect::inspect;
pub use real::{RealGit, TestSetup};
pub use text::{Explain, check_version, clean_line, explain};
pub use update::update_repository;

/// Runs one call of git and returns what it printed; the one place that starts a process.
pub trait GitRunner: Send + Sync {
    /// Runs `call`; `line` gets every cleaned line of progress as it arrives.
    fn run(
        &self,
        call: &GitCall,
        cancel: &Cancel,
        line: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitError>;
}

/// How a call meets the person: `Batch` never prompts, `Interactive` gives git the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Standard input is `/dev/null`, output is read by the runner, no prompt is possible.
    Batch,
    /// Git inherits the terminal and may ask for a password or a host key; no timeout.
    Interactive,
}

/// Decides the mode: an explicit flag wins, else interactive when both streams are terminals.
pub fn choose_mode(flag: Option<Mode>, stdin_is_tty: bool, stderr_is_tty: bool) -> Mode {
    match flag {
        Some(mode) => mode,
        None if stdin_is_tty && stderr_is_tty => Mode::Interactive,
        None => Mode::Batch,
    }
}

/// Which of the eleven calls of §5.8 a [`GitCall`] is (C0 to C10, in this order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    /// C0: `git --version`.
    Version,
    /// C1: clone into the `.new-` directory.
    Clone,
    /// C2: does the clone have this commit.
    HasCommit,
    /// C3: fetch the tip of the reference into `refs/noted/tip`.
    FetchTip,
    /// C3b: fetch one commit by id into `refs/noted/pin`.
    FetchCommit,
    /// C4: move HEAD (detached).
    Switch,
    /// C5: `status`.
    State,
    /// C6: read `remote.origin.url`.
    Origin,
    /// C7: is a branch, tag or remote-tracking ref holding HEAD.
    Orphan,
    /// C8: is one commit an ancestor of the other.
    Ancestor,
    /// C9: count the commits between two.
    Count,
    /// C10: is the clone shallow.
    Shallow,
}

/// One argument of a call: a constant of ours, or a value that passed a check and does not start with `-`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitArg(OsString);

impl GitArg {
    /// A constant argument (an option or a word of ours); never made from stored or typed text.
    pub fn flag(flag: &'static str) -> GitArg {
        GitArg(OsString::from(flag))
    }

    /// A value from a store, a typed text or a directory; refused when empty, when it holds a
    /// NUL, and when it starts with `-` (git would read it as an option). A second check after
    /// the pure ones of `noted_core::repository`.
    pub fn value(value: &str) -> Result<GitArg, GitFailure> {
        Self::joined("", value, "")
    }

    /// `prefix` + `value` + `suffix` as one argument (`--branch=REF`, `+refs/heads/REF:…`,
    /// `COMMIT^{commit}`, `A..B`); `value` is checked as in [`GitArg::value`].
    pub(crate) fn joined(prefix: &str, value: &str, suffix: &str) -> Result<GitArg, GitFailure> {
        if value.is_empty() {
            return Err(GitFailure::BadValue(
                "a value for git is empty; nothing was run".to_string(),
            ));
        }
        if value.starts_with('-') {
            return Err(GitFailure::BadValue(
                "a value for git cannot start with -, which git would read as an option; nothing was run"
                    .to_string(),
            ));
        }
        if value.contains('\0') {
            return Err(GitFailure::BadValue(
                "a value for git cannot hold a NUL; nothing was run".to_string(),
            ));
        }
        let mut arg = OsString::from(prefix);
        arg.push(value);
        arg.push(suffix);
        Ok(GitArg(arg))
    }

    /// An absolute path; a relative one could start with `-`.
    pub(crate) fn path(
        prefix: &str,
        path: &std::path::Path,
        suffix: &str,
    ) -> Result<GitArg, GitFailure> {
        if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) {
            return Err(GitFailure::BadValue(
                "a directory for git is not an absolute path; nothing was run".to_string(),
            ));
        }
        let mut arg = OsString::from(prefix);
        arg.push(path);
        arg.push(suffix);
        Ok(GitArg(arg))
    }

    /// The argument as the operating system gets it.
    pub fn as_os_str(&self) -> &OsStr {
        &self.0
    }
}

impl AsRef<OsStr> for GitArg {
    fn as_ref(&self) -> &OsStr {
        &self.0
    }
}

/// The directory that grows while a clone runs, and the size at which the runner stops it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeWatch {
    /// The directory whose size the runner reads (C1: `.noted/repos/.new-ITEMID-RID`).
    pub dir: PathBuf,
    /// The size in bytes at which the call is stopped like a cancel.
    pub max_bytes: u64,
}

/// One call of git: an argument vector, a working directory, an environment, a mode and a timeout.
#[derive(Debug, Clone)]
pub struct GitCall {
    /// Which of C0 to C10 this is.
    pub kind: CallKind,
    /// The arguments after `git`, in order.
    pub args: Vec<GitArg>,
    /// The working directory: `STORE/.noted/repos`.
    pub dir: PathBuf,
    /// The whole environment of the child (built from nothing, `env_clear` first).
    pub env: Vec<(OsString, OsString)>,
    /// The mode of this call.
    pub mode: Mode,
    /// The time limit; `Duration::ZERO` means none (interactive mode).
    pub timeout: Duration,
    /// Set on the clone call in batch mode: the directory to watch and its limit.
    pub size_watch: Option<SizeWatch>,
}

impl GitCall {
    /// The arguments as text, for tests and logs (lossy for bytes that are not UTF-8).
    pub fn args_lossy(&self) -> Vec<String> {
        self.args
            .iter()
            .map(|arg| arg.as_os_str().to_string_lossy().into_owned())
            .collect()
    }

    /// The value of one environment variable of the child, if it is set.
    pub fn env_value(&self, name: &str) -> Option<&OsStr> {
        self.env
            .iter()
            .find(|(key, _)| key == OsStr::new(name))
            .map(|(_, value)| value.as_os_str())
    }
}

/// What a finished call printed: the exit code (`None` when a signal ended it), standard output
/// and the last lines of standard error, already cleaned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitOutput {
    /// The exit code, `None` when the child was ended by a signal.
    pub code: Option<i32>,
    /// Standard output as bytes, at most `limits::GIT_MAX_OUTPUT_BYTES`.
    pub stdout: Vec<u8>,
    /// The last lines of standard error, each through [`clean_line`].
    pub stderr_tail: Vec<String>,
}

/// A token that stops a running call: cloning it shares the flag.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// A token that is not cancelled.
    pub fn new() -> Cancel {
        Cancel::default()
    }

    /// Asks every holder of this token to stop.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether `cancel` was called on this token or a clone of it.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Why a runner could not give a [`GitOutput`].
#[derive(Debug, Clone, thiserror::Error)]
pub enum GitError {
    /// The process did not start (git is missing, the directory is gone, …).
    #[error("git could not be started: {0}")]
    Spawn(String),
    /// Reading or supervising the child failed.
    #[error("git could not be run: {0}")]
    Io(String),
    /// The call was cancelled and the child has gone.
    #[error("stopped")]
    Stopped,
    /// The time limit of the call ran out and the child has gone.
    #[error("git took longer than {} and was stopped", text::duration_words(*.0))]
    TimedOut(Duration),
    /// The clone grew past this many bytes and the child has gone.
    #[error("{}", text::too_big_sentence(*.0))]
    TooBig(u64),
    /// The runner refused a call that is not one of C0 to C10 (nothing was started).
    #[error("{0}")]
    NotAllowed(String),
    /// [`FakeGit`] had no answer left for this call.
    #[error("FakeGit has no answer queued for this call")]
    NoAnswer,
}

/// The stored parts of one repository resource and the version of its item, as a front end showed them.
#[derive(Debug, Clone)]
pub struct Target {
    /// The item that holds the resource.
    pub item: ItemId,
    /// The six-character id of the resource.
    pub rid: String,
    /// The address as stored.
    pub address: String,
    /// The branch or tag as stored.
    pub git_ref: Option<String>,
    /// The pinned commit as stored.
    pub pin: Option<String>,
    /// The hash of the item as the front end showed it; the one write carries it.
    pub hash: Hash,
}

/// What `clone` is asked for.
#[derive(Debug, Clone, Copy)]
pub struct CloneOptions {
    /// `--depth N`: a shallow clone.
    pub depth: Option<u32>,
    /// `--max-size`: replaces `limits::CLONE_MAX_BYTES` for this command.
    pub max_bytes: Option<u64>,
    /// Batch or interactive.
    pub mode: Mode,
}

/// What `update` is asked for.
#[derive(Debug, Clone)]
pub struct UpdateOptions {
    /// `--to COMMIT`: pin this commit instead of the tip.
    pub to: Option<String>,
    /// Batch or interactive.
    pub mode: Mode,
}

/// An operation of the user's own that is in progress in a clone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// `.git/rebase-merge` or `.git/rebase-apply`.
    Rebase,
    /// `.git/MERGE_HEAD`.
    Merge,
    /// `.git/CHERRY_PICK_HEAD`.
    CherryPick,
    /// `.git/REVERT_HEAD`.
    Revert,
    /// `.git/BISECT_LOG`.
    Bisect,
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Operation::Rebase => "a rebase",
            Operation::Merge => "a merge",
            Operation::CherryPick => "a cherry-pick",
            Operation::Revert => "a revert",
            Operation::Bisect => "a bisect",
        })
    }
}

/// What is true of a clone on top of its state; each one is a flag in the sentence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CloneFlags {
    /// `status` shows tracked changes (or git printed something on standard error).
    pub tracked_changes: bool,
    /// HEAD is detached and no branch, tag or remote-tracking ref holds it.
    pub head_on_no_ref: bool,
    /// The clone is shallow.
    pub shallow: bool,
    /// An operation of the user's own is in progress.
    pub operation: Option<Operation>,
}

/// The state of one clone on this device (`repositories.md` §7.1); `Display` writes the sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloneState {
    /// There is no directory.
    NoClone,
    /// The directory is not a repository.
    Broken,
    /// `remote.origin.url` is not the address of the reference.
    Elsewhere {
        /// What the clone says.
        origin: String,
        /// What the reference says (`clone_address()`).
        expected: String,
    },
    /// The reference has no pin.
    NoPin {
        /// What is true of the clone.
        flags: CloneFlags,
    },
    /// HEAD is the pin.
    AtPin {
        /// The pinned commit.
        commit: String,
        /// The branch HEAD is on, `None` when detached.
        branch: Option<String>,
        /// What is true of the clone.
        flags: CloneFlags,
    },
    /// HEAD is an ancestor of the pin, which the clone has.
    Behind {
        /// The number of commits between HEAD and the pin.
        by: u64,
        /// What is true of the clone.
        flags: CloneFlags,
    },
    /// HEAD descends from the pin.
    Ahead {
        /// The number of commits between the pin and HEAD.
        by: u64,
        /// What is true of the clone.
        flags: CloneFlags,
    },
    /// The pin is in the clone and neither it nor HEAD is an ancestor of the other.
    Diverged {
        /// The commit of HEAD.
        head: String,
        /// The pinned commit.
        pin: String,
        /// What is true of the clone.
        flags: CloneFlags,
    },
    /// The pin is not in the clone.
    PinMissing {
        /// The pinned commit.
        pin: String,
        /// What is true of the clone.
        flags: CloneFlags,
    },
}

impl fmt::Display for CloneState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        text::write_state(self, f)
    }
}

/// What `clone` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloneOutcome {
    /// A new clone; `pinned` is true when it also wrote the pin it made.
    Cloned {
        /// The commit HEAD is at.
        commit: String,
        /// Whether the pin was written.
        pinned: bool,
    },
    /// An existing clone was moved to the pin.
    Moved {
        /// The commit HEAD is at.
        commit: String,
    },
    /// The clone was at the pin already.
    AlreadyAtPin,
    /// The clone was not moved; the text says why.
    NotMoved(String),
    /// The pin could not be fetched.
    PinMissing,
}

/// What `update` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    /// The tip was pinned; `moved` tells whether HEAD moved too.
    Pinned {
        /// The new pin.
        commit: String,
        /// Whether HEAD moved to it.
        moved: bool,
    },
    /// The pin is the tip already; nothing was written.
    AlreadyTip,
    /// The pin was written and HEAD stayed; `why` says why.
    PinnedNotMoved {
        /// The new pin.
        commit: String,
        /// Why HEAD stayed.
        why: String,
    },
}

/// What an action returns to a front end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitReport {
    /// A `clone` finished.
    Cloned(CloneOutcome),
    /// An `update` finished.
    Updated(UpdateOutcome),
    /// A `status` finished.
    State(CloneState),
}

/// Why an action stopped; `Display` is the plain sentence of `repositories.md` §6.9.
#[derive(Debug, thiserror::Error)]
pub enum GitFailure {
    /// A stored or typed value failed a check, or a call could not be built; git was not started.
    #[error("{0}")]
    BadValue(String),
    /// Another process holds the lock of this clone.
    #[error("another noted process is working on this clone")]
    Busy,
    /// Git failed; the text is one sentence.
    #[error("{0}")]
    Git(String),
    /// The call was cancelled.
    #[error("stopped")]
    Stopped,
    /// A call ran out of time.
    #[error("git took longer than {} and was stopped", text::duration_words(*.0))]
    TimedOut(Duration),
    /// The clone passed this many bytes and was stopped.
    #[error("{}", text::too_big_sentence(*.0))]
    TooBig(u64),
    /// The item changed while git was running; nothing was written.
    #[error("the item changed while git was running; nothing was written; run it again")]
    Stale,
    /// A rule refuses the move; the text says which.
    #[error("{0}")]
    NotAllowed(String),
    /// The one write of an action to the store failed.
    #[error(transparent)]
    Store(OpError),
}

impl From<GitError> for GitFailure {
    fn from(error: GitError) -> GitFailure {
        match error {
            GitError::Stopped => GitFailure::Stopped,
            GitError::TimedOut(limit) => GitFailure::TimedOut(limit),
            GitError::TooBig(limit) => GitFailure::TooBig(limit),
            GitError::NotAllowed(sentence) => GitFailure::BadValue(sentence),
            other => GitFailure::Git(clean_line(&other.to_string())),
        }
    }
}
