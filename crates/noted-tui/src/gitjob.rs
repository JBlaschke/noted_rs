//! The git worker of the TUI (`docs/DESIGN.md` §5.6, `docs/work/repositories.md` §10.3): a second
//! thread that runs one `noted-git` action at a time, so that a clone of twenty minutes does not
//! stop the saves behind it on the store worker. The thread reads no item and writes nothing but
//! the one pin that `noted_git` writes itself; every job is in batch mode, so git never asks.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use noted_core::{Hash, ItemId, Store};
use noted_git::{
    Cancel, CloneOptions, CloneOutcome, CloneState, GitFailure, GitReport, GitRunner, Mode, Target,
    UpdateOptions, UpdateOutcome, clean_line,
};

use crate::app::Msg;

/// The least time between two progress lines that reach the status line.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// One git job, as `update` builds it from the item as drawn: the target carries the item's hash.
#[derive(Debug, Clone)]
pub enum GitRequest {
    /// `c`: clone, or move an existing clone to the pin.
    Clone(Target, CloneOptions),
    /// `u`: fetch and pin the tip.
    Update(Target, UpdateOptions),
    /// `s`: read the state of the clone (local only).
    Status(Target),
}

impl PartialEq for GitRequest {
    fn eq(&self, other: &GitRequest) -> bool {
        fn same(a: &Target, b: &Target) -> bool {
            (&a.item, &a.rid, &a.address, &a.git_ref, &a.pin, &a.hash)
                == (&b.item, &b.rid, &b.address, &b.git_ref, &b.pin, &b.hash)
        }
        match (self, other) {
            (GitRequest::Clone(a, x), GitRequest::Clone(b, y)) => {
                same(a, b) && (x.depth, x.max_bytes, x.mode) == (y.depth, y.max_bytes, y.mode)
            }
            (GitRequest::Update(a, x), GitRequest::Update(b, y)) => {
                same(a, b) && (&x.to, x.mode) == (&y.to, y.mode)
            }
            (GitRequest::Status(a), GitRequest::Status(b)) => same(a, b),
            _ => false,
        }
    }
}

/// Which key made a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitKind {
    /// `c`.
    Clone,
    /// `u`.
    Update,
    /// `s`.
    Status,
}

impl GitRequest {
    /// What the request is about.
    pub fn target(&self) -> &Target {
        match self {
            GitRequest::Clone(target, _)
            | GitRequest::Update(target, _)
            | GitRequest::Status(target) => target,
        }
    }

    /// The key that makes it.
    pub fn kind(&self) -> GitKind {
        match self {
            GitRequest::Clone(..) => GitKind::Clone,
            GitRequest::Update(..) => GitKind::Update,
            GitRequest::Status(_) => GitKind::Status,
        }
    }
}

/// The answer of a job. `GitFailure` is neither `Clone` nor `PartialEq`, and `Msg` is both, so the
/// answer is shared and compared by what it says. After a clone or an update that worked, the
/// worker has read the state of the clone (local only, the same key press) and it comes along.
#[derive(Debug, Clone)]
pub struct GitAnswer {
    result: Arc<Result<GitReport, GitFailure>>,
    state: Option<CloneState>,
}

impl GitAnswer {
    /// Wraps the result of an action and the state that was read after it.
    pub fn new(result: Result<GitReport, GitFailure>, state: Option<CloneState>) -> GitAnswer {
        let state = match &result {
            Ok(GitReport::State(read)) => Some(read.clone()),
            _ => state,
        };
        GitAnswer {
            result: Arc::new(result),
            state,
        }
    }

    /// The result of the action.
    pub fn result(&self) -> &Result<GitReport, GitFailure> {
        &self.result
    }

    /// The state of the clone as the job left it, when it was read.
    pub fn state(&self) -> Option<&CloneState> {
        self.state.as_ref()
    }
}

impl PartialEq for GitAnswer {
    fn eq(&self, other: &GitAnswer) -> bool {
        self.state == other.state
            && match (self.result(), other.result()) {
                (Ok(a), Ok(b)) => a == b,
                (Err(a), Err(b)) => {
                    std::mem::discriminant(a) == std::mem::discriminant(b)
                        && a.to_string() == b.to_string()
                }
                _ => false,
            }
    }
}

/// The job that the state knows is running; `update` makes it with the effect.
#[derive(Debug, Clone, PartialEq)]
pub struct Running {
    /// The id the answers carry.
    pub id: u64,
    /// Which key started it.
    pub kind: GitKind,
    /// The item as drawn.
    pub item: ItemId,
    /// The resource.
    pub rid: String,
    /// The stored address, as the progress line names it.
    pub address: String,
    /// The pin as drawn, for the sentences of a finished job.
    pub pin: Option<String>,
    /// The reference as drawn.
    pub git_ref: Option<String>,
    /// The item's hash as drawn, which the request carried.
    pub hash: Hash,
    /// Set when `Esc` or `Stop git` asked it to stop.
    pub stopping: bool,
}

impl Running {
    /// The running job of a request, with the id `update` gave it.
    pub fn new(id: u64, request: &GitRequest) -> Running {
        let target = request.target();
        Running {
            id,
            kind: request.kind(),
            item: target.item,
            rid: target.rid.clone(),
            address: target.address.clone(),
            pin: target.pin.clone(),
            git_ref: target.git_ref.clone(),
            hash: target.hash,
            stopping: false,
        }
    }

    /// `cloning example.org:team/noted_rs.git`: what the progress lines belong to.
    pub fn progress_label(&self) -> String {
        let verb = match self.kind {
            GitKind::Clone => "cloning",
            GitKind::Update => "fetching",
            GitKind::Status => "reading",
        };
        format!("{verb} {}", short_address(&self.address))
    }
}

/// The address without scheme and user, `example.org:team/noted_rs.git` for an `ssh` address and
/// `example.org/team/noted_rs.git` for an `https` one; control characters are the caller's to drop.
pub fn short_address(address: &str) -> String {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let rest = rest.split_once('@').map_or(rest, |(_, rest)| rest);
    clean_line(rest)
}

/// The sentence of a finished job. The sentences are those of `noted-git` (`CloneState`) and
/// of `noted repo`; they are cleaned here because the values in them came from git.
pub fn report_sentence(report: &GitReport, running: &Running) -> String {
    let short = |commit: &str| clean_line(commit).chars().take(7).collect::<String>();
    let text = match report {
        GitReport::State(state) => state.to_string(),
        GitReport::Cloned(CloneOutcome::Cloned { commit, pinned }) => {
            let reference = running
                .git_ref
                .as_deref()
                .map(|r| format!(" ({})", clean_line(r)))
                .unwrap_or_default();
            let mut said = format!("cloned at {}{reference}", short(commit));
            if *pinned {
                said.push_str(&format!("; pinned {}", short(commit)));
            }
            said
        }
        GitReport::Cloned(CloneOutcome::Moved { commit }) => {
            format!("moved the clone to {}", short(commit))
        }
        GitReport::Cloned(CloneOutcome::AlreadyAtPin) => "already at the pin".to_owned(),
        GitReport::Cloned(CloneOutcome::NotMoved(why)) => clean_line(why),
        GitReport::Cloned(CloneOutcome::PinMissing) => format!(
            "the pin {} could not be fetched; the clone is not at the pin; u pins the tip",
            short(running.pin.as_deref().unwrap_or_default())
        ),
        GitReport::Updated(UpdateOutcome::Pinned {
            commit,
            moved: true,
        }) => {
            format!("pinned {}; the clone moved to it", short(commit))
        }
        GitReport::Updated(UpdateOutcome::Pinned {
            commit,
            moved: false,
        }) => {
            format!("pinned {}; the clone is at it", short(commit))
        }
        GitReport::Updated(UpdateOutcome::AlreadyTip) => "the pin is already the tip".to_owned(),
        GitReport::Updated(UpdateOutcome::PinnedNotMoved { commit, why }) => format!(
            "pinned {}; the clone was not moved ({})",
            short(commit),
            clean_line(why)
        ),
    };
    clean_line(&text)
}

/// Whether the report means that a pin was written, so that the item has a new hash.
pub fn wrote_pin(report: &GitReport) -> bool {
    matches!(
        report,
        GitReport::Cloned(CloneOutcome::Cloned { pinned: true, .. })
            | GitReport::Updated(
                UpdateOutcome::Pinned { .. } | UpdateOutcome::PinnedNotMoved { .. }
            )
    )
}

/// The sentence of a failed job, cleaned. A stopped job says what was kept.
pub fn failure_sentence(kind: GitKind, failure: &GitFailure) -> String {
    match (failure, kind) {
        (GitFailure::Stopped, GitKind::Clone) => "stopped; nothing was kept".to_owned(),
        (GitFailure::Stopped, GitKind::Update) => "stopped; nothing was written".to_owned(),
        (GitFailure::Stopped, GitKind::Status) => "stopped".to_owned(),
        (GitFailure::Stale, _) => {
            "changed meanwhile; nothing was written; press u again".to_owned()
        }
        (other, _) => clean_line(&other.to_string()),
    }
}

/// Lets at most ten lines a second through.
#[derive(Debug, Default)]
pub struct Throttle {
    last: Option<Instant>,
}

impl Throttle {
    /// Whether a line at `now` may be shown; a line that is let through starts the interval.
    pub fn allow(&mut self, now: Instant) -> bool {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < PROGRESS_INTERVAL)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

struct Job {
    id: u64,
    request: GitRequest,
    cancel: Cancel,
}

type Cancels = Arc<Mutex<HashMap<u64, Cancel>>>;

fn locked(cancels: &Cancels) -> MutexGuard<'_, HashMap<u64, Cancel>> {
    cancels
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The second thread: one [`GitRequest`] at a time. Dropping it stops the job that runs and waits
/// for the thread, so that no `git` of this process outlives it.
pub struct GitWorker {
    jobs: Option<Sender<Job>>,
    cancels: Cancels,
    thread: Option<JoinHandle<()>>,
}

impl GitWorker {
    /// Starts the thread. `runner` is `RealGit` in the program and `FakeGit` in tests; `store` is
    /// the one the actions write the pin to; every answer goes to `results`.
    pub fn spawn(store: Store, runner: Arc<dyn GitRunner>, results: Sender<Msg>) -> GitWorker {
        let (jobs, queue) = mpsc::channel::<Job>();
        let cancels: Cancels = Arc::default();
        let thread = std::thread::spawn({
            let cancels = cancels.clone();
            move || {
                for job in queue {
                    let id = job.id;
                    let answer = std::panic::catch_unwind(AssertUnwindSafe(|| {
                        run_job(&store, runner.as_ref(), &job, &results)
                    }))
                    .unwrap_or_else(|_| {
                        (
                            Err(GitFailure::Git(
                                "git could not be run: the job failed unexpectedly".to_owned(),
                            )),
                            None,
                        )
                    });
                    locked(&cancels).remove(&id);
                    if results
                        .send(Msg::GitDone(id, GitAnswer::new(answer.0, answer.1)))
                        .is_err()
                    {
                        break;
                    }
                }
            }
        });
        GitWorker {
            jobs: Some(jobs),
            cancels,
            thread: Some(thread),
        }
    }

    /// Queues a job under the id `update` gave it. Its `Cancel` exists from here on, so that a
    /// stop that comes before the thread starts it still reaches it.
    pub fn submit(&self, id: u64, request: GitRequest) {
        let cancel = Cancel::new();
        locked(&self.cancels).insert(id, cancel.clone());
        if let Some(jobs) = &self.jobs
            && jobs
                .send(Job {
                    id,
                    request,
                    cancel,
                })
                .is_err()
        {
            locked(&self.cancels).remove(&id);
        }
    }

    /// Asks the job to stop; the answer is `GitDone` with `GitFailure::Stopped`.
    pub fn cancel(&self, id: u64) {
        if let Some(cancel) = locked(&self.cancels).get(&id) {
            cancel.cancel();
        }
    }

    /// A handle that stops the running job and waits for it from another thread.
    pub fn stopper(&self) -> GitStop {
        GitStop {
            cancels: self.cancels.clone(),
        }
    }

    /// Stops what runs and waits for the thread.
    pub fn shutdown(&mut self) {
        for cancel in locked(&self.cancels).values() {
            cancel.cancel();
        }
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Stops the job of a [`GitWorker`] without owning it; for the thread that ends the process.
#[derive(Clone)]
pub struct GitStop {
    cancels: Cancels,
}

impl GitStop {
    /// Cancels every job and waits, at most `limit`, until the thread has finished with it (git
    /// reaped, its `.new-…` directory removed). Returns whether none is left.
    pub fn stop_and_wait(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            {
                let jobs = locked(&self.cancels);
                if jobs.is_empty() {
                    return true;
                }
                jobs.values().for_each(Cancel::cancel);
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for GitWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_job(
    store: &Store,
    runner: &dyn GitRunner,
    job: &Job,
    results: &Sender<Msg>,
) -> (Result<GitReport, GitFailure>, Option<CloneState>) {
    let id = job.id;
    let mut throttle = Throttle::default();
    let mut progress = |raw: &str| {
        let line = clean_line(raw);
        // `Cloning into '/path/of/the/store/...'` says nothing that the label does not.
        if !line.is_empty() && !line.starts_with("Cloning into") && throttle.allow(Instant::now()) {
            let _ = results.send(Msg::GitProgress(id, line));
        }
    };
    let result = match &job.request {
        GitRequest::Clone(target, options) => {
            let options = CloneOptions {
                mode: Mode::Batch,
                ..*options
            };
            noted_git::clone_repository(runner, store, target, options, &job.cancel, &mut progress)
                .map(GitReport::Cloned)
        }
        GitRequest::Update(target, options) => {
            let options = UpdateOptions {
                mode: Mode::Batch,
                ..options.clone()
            };
            noted_git::update_repository(runner, store, target, options, &job.cancel, &mut progress)
                .map(GitReport::Updated)
        }
        GitRequest::Status(target) => {
            noted_git::inspect(runner, store.dir(), target, &job.cancel).map(GitReport::State)
        }
    };
    let state = match (&job.request, &result) {
        (GitRequest::Status(_), _) | (_, Err(_)) => None,
        (request, Ok(report)) => {
            let mut target = request.target().clone();
            if let Some(commit) = pinned_commit(report) {
                target.pin = Some(commit);
            }
            noted_git::inspect(runner, store.dir(), &target, &job.cancel).ok()
        }
    };
    (result, state)
}

pub(crate) fn pinned_commit(report: &GitReport) -> Option<String> {
    match report {
        GitReport::Cloned(CloneOutcome::Cloned {
            commit,
            pinned: true,
        })
        | GitReport::Updated(
            UpdateOutcome::Pinned { commit, .. } | UpdateOutcome::PinnedNotMoved { commit, .. },
        ) => Some(commit.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_throttle_lets_ten_lines_a_second_through() {
        let start = Instant::now();
        let mut throttle = Throttle::default();
        let allowed = (0..100)
            .filter(|i| throttle.allow(start + Duration::from_millis(i * 10)))
            .count();
        assert_eq!(allowed, 10);
    }

    #[test]
    fn addresses_are_shown_without_scheme_and_user() {
        assert_eq!(
            short_address("git@example.org:team/noted_rs.git"),
            "example.org:team/noted_rs.git"
        );
        assert_eq!(
            short_address("https://example.org/team/noted_rs.git"),
            "example.org/team/noted_rs.git"
        );
    }

    #[test]
    fn stopped_jobs_say_what_was_kept() {
        assert_eq!(
            failure_sentence(GitKind::Clone, &GitFailure::Stopped),
            "stopped; nothing was kept"
        );
        assert_eq!(
            failure_sentence(GitKind::Update, &GitFailure::Stopped),
            "stopped; nothing was written"
        );
        assert_eq!(
            failure_sentence(GitKind::Update, &GitFailure::Stale),
            "changed meanwhile; nothing was written; press u again"
        );
    }

    #[test]
    fn a_failure_sentence_is_cleaned() {
        let said = failure_sentence(
            GitKind::Clone,
            &GitFailure::Git("fatal: \u{1b}[2Jbad\u{202e}".into()),
        );
        assert!(
            !said.contains('\u{1b}') && !said.contains('\u{202e}'),
            "{said:?}"
        );
    }

    #[test]
    fn a_missing_pin_names_the_key_of_the_tui_not_the_command_of_the_cli() {
        // The CLI says `noted repo update pins the tip`; here the way to it is the `u` key.
        let target = noted_git::Target {
            item: noted_core::ItemId::generate(),
            rid: "r4m7qa".into(),
            address: "https://example.org/team/noted_rs.git".into(),
            git_ref: None,
            pin: Some("4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4".into()),
            hash: noted_core::Hash::of(b"x"),
        };
        let options = noted_git::CloneOptions {
            depth: None,
            max_bytes: None,
            mode: noted_git::Mode::Batch,
        };
        let running = Running::new(1, &GitRequest::Clone(target, options));
        assert_eq!(
            report_sentence(&GitReport::Cloned(CloneOutcome::PinMissing), &running),
            "the pin 4f0b6a5 could not be fetched; the clone is not at the pin; u pins the tip"
        );
    }

    #[test]
    fn only_a_pin_that_was_written_counts() {
        assert!(wrote_pin(&GitReport::Cloned(CloneOutcome::Cloned {
            commit: "a".repeat(40),
            pinned: true,
        })));
        assert!(!wrote_pin(&GitReport::Cloned(CloneOutcome::Cloned {
            commit: "a".repeat(40),
            pinned: false,
        })));
        assert!(!wrote_pin(&GitReport::Cloned(CloneOutcome::AlreadyAtPin)));
    }
}
