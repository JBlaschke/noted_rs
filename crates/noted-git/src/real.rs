//! The runner that starts `git` (`DESIGN.md` §5.8 rules 5 and 6, `repositories.md` §5.3, §5.4
//! and §6.3 to §6.8).
//!
//! A call is audited first and run exactly as it is: the arguments are never built or changed
//! here, and the environment of the child is `GitCall::env` and nothing else. In batch mode the
//! child leads a process group of its own, standard input is `/dev/null`, and one supervisor
//! thread reads both pipes, watches the clock, the `Cancel` and the size of a clone, and stops the
//! whole group when it must. The line callback runs on the thread that called `run`, so a slow
//! callback never delays the supervisor and a panicking one still stops the child.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use crate::env::audit;
use crate::{CallKind, Cancel, GitCall, GitError, GitOutput, GitRunner};

/// What `GIT_ALLOW_PROTOCOL` is in a runner of tests: the product's value, and `file`.
const PROTOCOLS_FOR_TESTS: &str = "http:https:ssh:file";

/// What a test gives `RealGit::for_tests`.
#[derive(Debug, Clone)]
pub struct TestSetup {
    /// The home directory of the child. The `HOME` of the call is replaced and its
    /// `XDG_CONFIG_HOME` dropped, and the system configuration is switched off, so that a test
    /// reads no configuration of the machine that runs it.
    pub home: PathBuf,
}

/// The runner that starts `git`: `new()` allows `http:https:ssh` exactly, `for_tests` adds `file`.
#[derive(Debug)]
pub struct RealGit {
    test: Option<TestSetup>,
}

impl RealGit {
    /// The runner of the product: `GIT_ALLOW_PROTOCOL` is `http:https:ssh`, exactly.
    pub fn new() -> RealGit {
        RealGit { test: None }
    }

    /// The runner of tests: also allows `file`, for a local repository behind `insteadOf`.
    ///
    /// Only the tests of this crate and of the actions call it; a test of `tests/boundary.rs`
    /// reads the sources of every other crate and fails if one names it.
    #[doc(hidden)]
    pub fn for_tests(setup: TestSetup) -> RealGit {
        RealGit { test: Some(setup) }
    }

    /// The environment of the child: the call's own, except in a runner of tests, which replaces
    /// four names after the audit has passed (never in `new()`; the audit would refuse them).
    fn child_env(&self, call: &GitCall) -> Vec<(OsString, OsString)> {
        let Some(setup) = &self.test else {
            return call.env.clone();
        };
        const REPLACED: [&str; 4] = [
            "HOME",
            "XDG_CONFIG_HOME",
            "GIT_ALLOW_PROTOCOL",
            "GIT_CONFIG_NOSYSTEM",
        ];
        let mut env: Vec<(OsString, OsString)> = call
            .env
            .iter()
            .filter(|(name, _)| !REPLACED.iter().any(|replaced| OsStr::new(replaced) == name))
            .cloned()
            .collect();
        env.push(("HOME".into(), setup.home.clone().into_os_string()));
        env.push(("GIT_ALLOW_PROTOCOL".into(), PROTOCOLS_FOR_TESTS.into()));
        env.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
        env
    }
}

impl Default for RealGit {
    fn default() -> Self {
        Self::new()
    }
}

impl RealGit {
    /// [`GitRunner::run`] with the free space a clone needs as a parameter (a test gives a number
    /// that no volume has).
    fn run_with_room(
        &self,
        call: &GitCall,
        cancel: &Cancel,
        line: &mut dyn FnMut(&str),
        room_for_a_clone: u64,
    ) -> Result<GitOutput, GitError> {
        audit(call).map_err(GitError::NotAllowed)?;
        if cancel.is_cancelled() {
            return Err(GitError::Stopped);
        }
        if call.kind == CallKind::Clone {
            check_free_space(call, room_for_a_clone)?;
        }
        sys::run(call, self.child_env(call), cancel, line)
    }
}

impl GitRunner for RealGit {
    fn run(
        &self,
        call: &GitCall,
        cancel: &Cancel,
        line: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitError> {
        self.run_with_room(call, cancel, line, noted_core::limits::CLONE_MIN_FREE_BYTES)
    }
}

/// Refuses a clone when the volume of its directory has less than `needed` bytes free; a volume
/// that cannot be asked is not a reason to refuse (the start then fails or succeeds on its own).
fn check_free_space(call: &GitCall, needed: u64) -> Result<(), GitError> {
    let Some(free) = sys::free_bytes(&call.dir) else {
        return Ok(());
    };
    if free >= needed {
        return Ok(());
    }
    Err(GitError::NotAllowed(format!(
        "not enough free space for a clone ({} MiB needed, {} MiB free)",
        needed >> 20,
        free >> 20
    )))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod sys {
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::fs;
    use std::io::{self, ErrorKind, Read};
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::process::CommandExt;
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::path::Path;
    use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{SyncSender, sync_channel};
    use std::thread;
    use std::time::{Duration, Instant};

    use noted_core::limits;
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl, statvfs};
    use rustix::io::{Errno, retry_on_intr};
    use rustix::process::{
        Pid, Signal, WaitId, WaitIdOptions, getpriority_pgrp, kill_process, kill_process_group,
        test_kill_process_group, waitid,
    };

    use crate::text::clean_line;
    use crate::{CallKind, Cancel, GitCall, GitError, GitOutput, Mode};

    /// The sleep of the supervisor while nothing happens: it starts short, so that a fast call is
    /// not slowed, and grows to the smaller of this and `GIT_POLL`.
    const IDLE_MIN: Duration = Duration::from_millis(1);
    const IDLE_MAX: Duration = Duration::from_millis(10);
    /// How often the stop sequence looks at the child.
    const STOP_TICK: Duration = Duration::from_millis(5);
    /// How long the supervisor waits for a group to go after `KILL`.
    const KILL_WAIT: Duration = Duration::from_secs(5);
    /// How long it keeps reading after the child has gone and its group is empty (a process
    /// outside the group may still hold a pipe; after this it is left alone).
    const DRAIN: Duration = Duration::from_secs(1);
    /// How often the size of a clone is summed, and the most time one sum may take.
    const SIZE_EVERY: Duration = Duration::from_secs(2);
    const SCAN_BUDGET: Duration = Duration::from_millis(250);
    /// The unit of `MetadataExt::blocks`, on Linux and on macOS.
    const BLOCK: u64 = 512;
    /// Reads: bytes per read, reads per stream before the other stream and the clock are looked at.
    const READ_CHUNK: usize = 8192;
    const READS_PER_PUMP: usize = 16;
    /// Longest line of standard error kept, in bytes; the rest of a longer line is dropped.
    const MAX_LINE_BYTES: usize = 4096;
    /// Lines that wait for the callback; a callback that falls further behind loses progress lines.
    const LINE_QUEUE: usize = 64;

    pub(super) fn free_bytes(dir: &Path) -> Option<u64> {
        let stat = statvfs(dir).ok()?;
        Some(stat.f_bavail.saturating_mul(stat.f_frsize))
    }

    pub(super) fn run(
        call: &GitCall,
        env: Vec<(OsString, OsString)>,
        cancel: &Cancel,
        line: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitError> {
        let batch = call.mode == Mode::Batch;
        let mut command = Command::new("git");
        command
            .args(call.args.iter().map(crate::GitArg::as_os_str))
            .current_dir(&call.dir)
            .env_clear()
            .envs(env);
        if batch {
            command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .process_group(0);
        } else {
            // A group of its own would be a background group of the terminal: git could not ask.
            command
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit());
        }
        let mut child = command.spawn().map_err(|error| spawn_error(&error, call))?;
        let pipes = (child.stdout.take(), child.stderr.take());
        let leader = Leader {
            pid: Pid::from_child(&child),
            child,
            group: batch,
            status: None,
            settled: false,
        };
        if !batch {
            return supervise_terminal(leader, cancel);
        }
        let (Some(out), Some(err)) = pipes else {
            return Err(GitError::Io("the output of git could not be read".into()));
        };
        let capture = Capture::new(out, err).map_err(|error| io_error(&error))?;
        let (tx, rx) = sync_channel::<String>(LINE_QUEUE);
        let flags = Flags::default();
        thread::scope(|scope| {
            let worker = thread::Builder::new()
                .name("noted-git-supervisor".into())
                .spawn_scoped(scope, || {
                    supervise(leader, capture, call, cancel, &flags, tx)
                })
                .map_err(|error| io_error(&error))?;
            let mut panicked = None;
            for text in rx {
                if panicked.is_some() || flags.halt.load(Ordering::SeqCst) {
                    continue;
                }
                if let Err(payload) = catch_unwind(AssertUnwindSafe(|| line(&text))) {
                    flags.abandon.store(true, Ordering::SeqCst);
                    panicked = Some(payload);
                }
            }
            let result = match worker.join() {
                Ok(result) => result,
                Err(payload) => resume_unwind(payload),
            };
            if let Some(payload) = panicked {
                resume_unwind(payload);
            }
            result
        })
    }

    /// What the two threads tell each other: the callback panicked (`abandon`: stop the child),
    /// and the supervisor has decided to stop (`halt`: lines still queued are not delivered).
    #[derive(Default)]
    struct Flags {
        abandon: AtomicBool,
        halt: AtomicBool,
    }

    fn spawn_error(error: &io::Error, call: &GitCall) -> GitError {
        let text = if error.kind() != ErrorKind::NotFound {
            error.to_string()
        } else if call.dir.is_dir() {
            "git was not found on PATH".to_string()
        } else {
            format!("the directory {} does not exist", call.dir.display())
        };
        GitError::Spawn(clean_line(&text))
    }

    fn io_error(error: &io::Error) -> GitError {
        GitError::Io(clean_line(&error.to_string()))
    }

    /// The child, the group it leads, and what is known of its end. Dropping it before it is
    /// settled (a panic, an early return) stops the group.
    struct Leader {
        child: Child,
        pid: Pid,
        group: bool,
        status: Option<ExitStatus>,
        settled: bool,
    }

    impl Leader {
        /// Whether the child has exited, without reaping it: an exited leader that is not reaped
        /// keeps its process id from being reused as another group's id. macOS answers
        /// `waitid(WEXITED)` for a child that is only stopped too, so the answer is looked at.
        fn exited(&self) -> io::Result<bool> {
            if self.status.is_some() {
                return Ok(true);
            }
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
            let state = retry_on_intr(|| waitid(WaitId::Pid(self.pid), options))?;
            Ok(state.is_some_and(|s| s.exited() || s.killed() || s.dumped()))
        }

        fn reap(&mut self) -> io::Result<ExitStatus> {
            if let Some(status) = self.status {
                return Ok(status);
            }
            let status = self.child.wait()?;
            self.status = Some(status);
            Ok(status)
        }

        /// Sends a signal to the group (batch) or to the child alone (interactive: the group is
        /// the caller's own). Errors are not looked at: `ESRCH` means it has gone, and `EPERM`
        /// is what macOS answers for a group that holds only zombies.
        fn send(&self, signal: Signal) {
            if self.group {
                let _ = retry_on_intr(|| kill_process_group(self.pid, signal));
            } else if self.status.is_none() {
                let _ = retry_on_intr(|| kill_process(self.pid, signal));
            }
        }

        /// Whether no process of the group is left. Asked only after the leader is reaped: before
        /// that, on Linux, its zombie is a member. An empty group frees its id, so a group that
        /// answers "present" here is still the one this child led.
        fn members_gone(&self) -> bool {
            if !self.group {
                return true;
            }
            match retry_on_intr(|| test_kill_process_group(self.pid)) {
                Err(Errno::SRCH) => true,
                // macOS: only zombies are left (or members that cannot be signalled).
                Err(Errno::PERM) => getpriority_pgrp(Some(self.pid)) == Err(Errno::SRCH),
                _ => false,
            }
        }

        /// `TERM`, `CONT` (a stopped process acts on `TERM` only when it runs), `GIT_STOP_GRACE`,
        /// `KILL`, then waits until the child is reaped and its group is empty. A leader that is
        /// still not gone `KILL_WAIT` after `KILL` is an error; members that remain after the
        /// leader is reaped are given up on (a zombie that an init never reaps, a process in an
        /// uninterruptible wait).
        fn stop(&mut self, capture: &mut Capture) -> Result<(), String> {
            self.send(Signal::TERM);
            self.send(Signal::CONT);
            let grace_end = Instant::now() + limits::GIT_STOP_GRACE;
            let mut kill_end: Option<Instant> = None;
            loop {
                // A child blocked on a full pipe still dies by a signal; reading keeps it moving.
                capture.pump(None);
                if self.status.is_none() && self.exited().map_err(|e| e.to_string())? {
                    self.reap().map_err(|e| e.to_string())?;
                }
                let now = Instant::now();
                match kill_end {
                    None if now >= grace_end => {
                        self.send(Signal::KILL);
                        kill_end = Some(now + KILL_WAIT);
                    }
                    Some(end) if now >= end => {
                        self.settled = self.status.is_some();
                        return if self.settled {
                            Ok(())
                        } else {
                            Err("a git process did not stop after KILL".to_string())
                        };
                    }
                    _ => {}
                }
                if self.status.is_some() && self.members_gone() {
                    self.settled = true;
                    return Ok(());
                }
                thread::sleep(STOP_TICK);
            }
        }
    }

    impl Drop for Leader {
        fn drop(&mut self) {
            if !self.settled {
                let _ = self.stop(&mut Capture::none());
            }
        }
    }

    /// Interactive mode: no pipes, no timeout; only a `Cancel` stops the child.
    fn supervise_terminal(mut leader: Leader, cancel: &Cancel) -> Result<GitOutput, GitError> {
        loop {
            if leader.exited().map_err(|error| io_error(&error))? {
                break;
            }
            if cancel.is_cancelled() {
                leader.stop(&mut Capture::none()).map_err(GitError::Io)?;
                return Err(GitError::Stopped);
            }
            thread::sleep(limits::GIT_POLL.min(IDLE_MAX));
        }
        let status = leader.reap().map_err(|error| io_error(&error))?;
        leader.settled = true;
        Ok(GitOutput {
            code: status.code(),
            ..GitOutput::default()
        })
    }

    /// Batch mode, on the supervisor thread: reads, checks the clock, the `Cancel`, the abandon
    /// flag (the callback panicked) and the size of a clone, and ends in a result.
    fn supervise(
        mut leader: Leader,
        mut capture: Capture,
        call: &GitCall,
        cancel: &Cancel,
        flags: &Flags,
        tx: SyncSender<String>,
    ) -> Result<GitOutput, GitError> {
        let started = Instant::now();
        let deadline = (!call.timeout.is_zero()).then(|| started + call.timeout);
        let mut next_scan = started + SIZE_EVERY;
        let mut idle = IDLE_MIN;
        let reason = loop {
            let moved = capture.pump(Some(&tx));
            if cancel.is_cancelled() || flags.abandon.load(Ordering::SeqCst) {
                break GitError::Stopped;
            }
            let now = Instant::now();
            if deadline.is_some_and(|end| now >= end) {
                break GitError::TimedOut(call.timeout);
            }
            if let Some(watch) = &call.size_watch
                && now >= next_scan
            {
                if tree_size(&watch.dir, SCAN_BUDGET, watch.max_bytes) > watch.max_bytes {
                    break GitError::TooBig(watch.max_bytes);
                }
                next_scan = Instant::now() + SIZE_EVERY;
            }
            match leader.exited() {
                Ok(true) => return finish(leader, capture, call, &tx),
                Ok(false) => {}
                Err(error) => break io_error(&error),
            }
            if moved {
                idle = IDLE_MIN;
            } else {
                thread::sleep(idle);
                idle = (idle * 2).min(limits::GIT_POLL.min(IDLE_MAX));
            }
        };
        flags.halt.store(true, Ordering::SeqCst);
        leader.stop(&mut capture).map_err(GitError::Io)?;
        Err(reason)
    }

    /// The child has exited: reap it, end what it left in its group (a process that holds the
    /// pipes), read what is left, and judge the size of a clone once more.
    fn finish(
        mut leader: Leader,
        mut capture: Capture,
        call: &GitCall,
        tx: &SyncSender<String>,
    ) -> Result<GitOutput, GitError> {
        let status = leader.reap().map_err(|error| io_error(&error))?;
        if leader.members_gone() {
            leader.settled = true;
        } else {
            leader.stop(&mut capture).map_err(GitError::Io)?;
        }
        capture.drain(tx);
        if let Some(watch) = &call.size_watch
            && call.kind == CallKind::Clone
            && tree_size(&watch.dir, SCAN_BUDGET, watch.max_bytes) > watch.max_bytes
        {
            return Err(GitError::TooBig(watch.max_bytes));
        }
        // C5 alone keeps what came: its headers are first and its reader takes an answer as long
        // as the bound as tracked changes, so a cut prefix is never read as a clean tree.
        if capture.over && call.kind != CallKind::State {
            return Err(GitError::Io(format!(
                "the answer on standard output was longer than {} KiB and was not used",
                limits::GIT_MAX_OUTPUT_BYTES / 1024
            )));
        }
        Ok(GitOutput {
            code: status.code(),
            stdout: capture.stdout,
            stderr_tail: capture.tail.lines.into(),
        })
    }

    /// What one entry takes: the larger of its length and the blocks the volume gave it (a file of
    /// ten bytes takes a whole block, and a tree of small files is far larger than its lengths).
    fn entry_size(meta: &fs::Metadata) -> u64 {
        meta.len().max(meta.blocks().saturating_mul(BLOCK))
    }

    /// The sum of `entry_size` of every entry under `root` (links not followed); it stops at
    /// `limit`, and when `budget` is used up it returns what it has.
    fn tree_size(root: &Path, budget: Duration, limit: u64) -> u64 {
        let started = Instant::now();
        let mut total = 0u64;
        let mut seen = 0usize;
        let mut dirs = vec![root.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.filter_map(Result::ok) {
                seen += 1;
                if seen.is_multiple_of(256) && started.elapsed() >= budget {
                    return total;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if meta.is_dir() {
                    dirs.push(entry.path());
                }
                total = total.saturating_add(entry_size(&meta));
                if total > limit {
                    return total;
                }
            }
        }
        total
    }

    /// The last cleaned lines of standard error, at most `GIT_MAX_OUTPUT_BYTES` of them.
    #[derive(Default)]
    struct Tail {
        lines: VecDeque<String>,
        bytes: usize,
    }

    impl Tail {
        fn push(&mut self, line: String) {
            self.bytes += line.len();
            self.lines.push_back(line);
            while self.bytes > limits::GIT_MAX_OUTPUT_BYTES {
                match self.lines.pop_front() {
                    Some(old) => self.bytes -= old.len(),
                    None => break,
                }
            }
        }
    }

    /// Cuts bytes at `\n` and `\r`, keeps at most `MAX_LINE_BYTES` of a line and gives back the
    /// cleaned lines that are not empty.
    #[derive(Default)]
    struct Splitter {
        line: Vec<u8>,
    }

    impl Splitter {
        fn feed(&mut self, bytes: &[u8], emit: &mut impl FnMut(String)) {
            for &byte in bytes {
                if byte == b'\n' || byte == b'\r' {
                    self.flush(emit);
                } else if self.line.len() < MAX_LINE_BYTES {
                    self.line.push(byte);
                }
            }
        }

        fn flush(&mut self, emit: &mut impl FnMut(String)) {
            if self.line.is_empty() {
                return;
            }
            let cleaned = clean_line(&String::from_utf8_lossy(&self.line));
            self.line.clear();
            if !cleaned.is_empty() {
                emit(cleaned);
            }
        }
    }

    /// The two pipes of a batch child, read without blocking, and what they gave. Standard
    /// output is kept as bytes, up to `GIT_MAX_OUTPUT_BYTES`; `over` is set when more came (the
    /// rest is read and dropped, so that git ends on its own; `finish` makes an error of it, except
    /// for C5). The lines of standard error go to the callback and the tail.
    struct Capture {
        out: Option<ChildStdout>,
        err: Option<ChildStderr>,
        stdout: Vec<u8>,
        over: bool,
        tail: Tail,
        split: Splitter,
    }

    impl Capture {
        fn new(out: ChildStdout, err: ChildStderr) -> io::Result<Capture> {
            set_nonblocking(&out)?;
            set_nonblocking(&err)?;
            Ok(Capture {
                out: Some(out),
                err: Some(err),
                ..Capture::none()
            })
        }

        fn none() -> Capture {
            Capture {
                out: None,
                err: None,
                stdout: Vec::new(),
                over: false,
                tail: Tail::default(),
                split: Splitter::default(),
            }
        }

        fn eof(&self) -> bool {
            self.out.is_none() && self.err.is_none()
        }

        /// Reads what is there; `tx` is `None` after the supervisor has decided to stop. Returns
        /// whether it read anything.
        fn pump(&mut self, tx: Option<&SyncSender<String>>) -> bool {
            let mut buf = [0u8; READ_CHUNK];
            let mut moved = false;
            for _ in 0..READS_PER_PUMP {
                let Some(n) = read_some(&mut self.out, &mut buf) else {
                    break;
                };
                moved = true;
                let room = limits::GIT_MAX_OUTPUT_BYTES.saturating_sub(self.stdout.len());
                self.stdout.extend_from_slice(&buf[..n.min(room)]);
                self.over |= n > room;
            }
            for _ in 0..READS_PER_PUMP {
                let Some(n) = read_some(&mut self.err, &mut buf) else {
                    break;
                };
                moved = true;
                let Capture { split, tail, .. } = self;
                split.feed(&buf[..n], &mut |line| report(tx, tail, line));
            }
            moved
        }

        /// Reads until both pipes are at their end or `DRAIN` is over, then closes them.
        fn drain(&mut self, tx: &SyncSender<String>) {
            let end = Instant::now() + DRAIN;
            while !self.eof() && Instant::now() < end {
                if !self.pump(Some(tx)) {
                    thread::sleep(IDLE_MIN);
                }
            }
            let Capture { split, tail, .. } = self;
            split.flush(&mut |line| report(Some(tx), tail, line));
            self.out = None;
            self.err = None;
        }
    }

    fn report(tx: Option<&SyncSender<String>>, tail: &mut Tail, line: String) {
        if let Some(tx) = tx {
            let _ = tx.try_send(line.clone());
        }
        tail.push(line);
    }

    fn set_nonblocking<Fd: std::os::fd::AsFd>(fd: &Fd) -> io::Result<()> {
        let flags = fcntl_getfl(fd)?;
        fcntl_setfl(fd, flags | OFlags::NONBLOCK)?;
        Ok(())
    }

    /// One read of a pipe: `Some(n)` for data; `None` when nothing is there now, or when the pipe
    /// has ended or failed (it is then closed).
    fn read_some<R: Read>(slot: &mut Option<R>, buf: &mut [u8]) -> Option<usize> {
        let reader = slot.as_mut()?;
        loop {
            match reader.read(buf) {
                Ok(0) => {
                    *slot = None;
                    return None;
                }
                Ok(n) => return Some(n),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => return None,
                Err(_) => {
                    *slot = None;
                    return None;
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn split(chunks: &[&[u8]]) -> Vec<String> {
            let mut splitter = Splitter::default();
            let mut lines = Vec::new();
            for chunk in chunks {
                splitter.feed(chunk, &mut |line| lines.push(line));
            }
            splitter.flush(&mut |line| lines.push(line));
            lines
        }

        #[test]
        fn lines_end_at_newline_and_carriage_return() {
            assert_eq!(
                split(&[b"one\ntwo\r10%\r20%\r\nthree"]),
                ["one", "two", "10%", "20%", "three"]
            );
        }

        #[test]
        fn a_line_may_arrive_in_pieces_and_empty_lines_are_not_reported() {
            assert_eq!(
                split(&[b"re", b"mote: ", b"hi\n\n\r\n", b"x"]),
                ["remote: hi", "x"]
            );
        }

        #[test]
        fn a_line_is_cleaned_and_cut() {
            let mut long = b"\x1b[31mred\x1b[0m ".to_vec();
            long.extend(std::iter::repeat_n(b'a', 10_000));
            let lines = split(&[&long, b"\n", b"\x1b]0;title\x07done\n"]);
            assert_eq!(lines.len(), 2);
            assert!(lines[0].starts_with("red aaa"));
            assert!(lines[0].chars().count() <= 300);
            assert!(lines.iter().all(|line| !line.contains('\u{1b}')));
            assert_eq!(lines[1], "done");
        }

        #[test]
        fn a_line_that_is_not_utf8_is_read_lossily() {
            assert_eq!(split(&[b"a\xffb\n"]), ["a\u{fffd}b"]);
        }

        #[test]
        fn the_tail_keeps_the_last_lines_within_the_byte_limit() {
            let mut tail = Tail::default();
            let line = "x".repeat(1000);
            for _ in 0..1000 {
                tail.push(line.clone());
            }
            tail.push("last".to_string());
            assert!(tail.bytes <= limits::GIT_MAX_OUTPUT_BYTES);
            assert_eq!(tail.lines.back().map(String::as_str), Some("last"));
            assert!(tail.lines.len() > 200);
        }

        #[test]
        fn the_size_of_a_tree_counts_each_entry_by_its_length_or_its_blocks_and_stops_at_the_limit()
        {
            let dir = tempfile_dir("size");
            fs::create_dir_all(dir.join("a/b")).unwrap();
            fs::write(dir.join("one"), vec![0u8; 1000]).unwrap();
            fs::write(dir.join("a/two"), vec![0u8; 2000]).unwrap();
            fs::write(dir.join("a/b/three"), vec![0u8; 3000]).unwrap();
            let each = |path: &str| {
                let meta = fs::symlink_metadata(dir.join(path)).unwrap();
                meta.len().max(meta.blocks() * 512)
            };
            let want: u64 = ["one", "a", "a/two", "a/b", "a/b/three"]
                .into_iter()
                .map(each)
                .sum();
            assert!(want >= 6000, "{want}");
            assert_eq!(tree_size(&dir, Duration::from_secs(5), u64::MAX), want);
            assert!(tree_size(&dir, Duration::from_secs(5), 1500) > 1500);
            assert_eq!(
                tree_size(&dir.join("missing"), Duration::from_secs(5), 1),
                0
            );
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn a_link_is_counted_as_a_link_and_never_followed() {
            let dir = tempfile_dir("size-link");
            let outside = tempfile_dir("size-outside");
            fs::write(outside.join("big"), vec![0u8; 1 << 20]).unwrap();
            fs::create_dir_all(dir.join("tree")).unwrap();
            std::os::unix::fs::symlink(outside.join("big"), dir.join("link")).unwrap();
            std::os::unix::fs::symlink(outside.join("big"), dir.join("tree/deep")).unwrap();
            std::os::unix::fs::symlink(&outside, dir.join("dirlink")).unwrap();
            let size = tree_size(&dir, Duration::from_secs(5), u64::MAX);
            assert!(size < 64 * 1024, "{size}");
            fs::remove_dir_all(&dir).unwrap();
            fs::remove_dir_all(&outside).unwrap();
        }

        #[test]
        fn the_text_of_an_io_error_and_of_a_spawn_error_is_cleaned() {
            // An escape sequence, a title sequence with a bell, a carriage return and a newline.
            let dirty =
                || io::Error::other("bad \u{1b}[31mred\u{1b}[0m \u{1b}]0;title\u{7}thing\r\nnext");
            let GitError::Io(text) = io_error(&dirty()) else {
                panic!("not an Io error");
            };
            assert_eq!(text, "bad red thingnext");

            let call = GitCall {
                kind: CallKind::Version,
                args: Vec::new(),
                dir: std::path::PathBuf::from("/"),
                env: Vec::new(),
                mode: Mode::Batch,
                timeout: Duration::ZERO,
                size_watch: None,
            };
            let GitError::Spawn(text) = spawn_error(&dirty(), &call) else {
                panic!("not a Spawn error");
            };
            assert_eq!(text, "bad red thingnext");
        }

        fn tempfile_dir(name: &str) -> std::path::PathBuf {
            let dir = std::env::temp_dir().join(format!(
                "noted-git-real-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            dir
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod sys {
    use std::ffi::OsString;
    use std::path::Path;

    use crate::{Cancel, GitCall, GitError, GitOutput};

    pub(super) fn free_bytes(_dir: &Path) -> Option<u64> {
        None
    }

    pub(super) fn run(
        _call: &GitCall,
        _env: Vec<(OsString, OsString)>,
        _cancel: &Cancel,
        _line: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitError> {
        Err(GitError::Spawn(
            "running git is supported on Linux and macOS only".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use noted_core::ItemId;

    use super::*;
    use crate::{Calls, Mode};

    fn version_call() -> GitCall {
        let calls = Calls::with_lookup(
            Path::new("/store"),
            &ItemId::from_parts(1_700_000_000_000, 7),
            "abc123",
            Mode::Batch,
            &|name| match name {
                "HOME" => Some("/home/someone".into()),
                "PATH" => Some("/usr/bin".into()),
                "XDG_CONFIG_HOME" => Some("/home/someone/.config".into()),
                _ => None,
            },
        )
        .expect("calls");
        calls.version()
    }

    fn value(env: &[(OsString, OsString)], name: &str) -> Vec<String> {
        env.iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_runner_of_the_product_passes_the_environment_of_the_call_unchanged() {
        let call = version_call();
        let env = RealGit::new().child_env(&call);
        assert_eq!(env, call.env);
        assert_eq!(value(&env, "GIT_ALLOW_PROTOCOL"), ["http:https:ssh"]);
        assert_eq!(value(&env, "HOME"), ["/home/someone"]);
        assert!(value(&env, "GIT_CONFIG_NOSYSTEM").is_empty());
    }

    #[test]
    fn the_runner_of_tests_adds_file_and_a_home_and_nothing_else() {
        let call = version_call();
        let real = RealGit::for_tests(TestSetup {
            home: "/tmp/test-home".into(),
        });
        let env = real.child_env(&call);
        assert_eq!(value(&env, "GIT_ALLOW_PROTOCOL"), ["http:https:ssh:file"]);
        assert_eq!(value(&env, "HOME"), ["/tmp/test-home"]);
        assert_eq!(value(&env, "GIT_CONFIG_NOSYSTEM"), ["1"]);
        assert!(value(&env, "XDG_CONFIG_HOME").is_empty());
        let names = |env: &[(OsString, OsString)]| {
            let mut names: Vec<String> = env
                .iter()
                .map(|(key, _)| key.to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let mut want = names(&call.env);
        want.retain(|name| name != "XDG_CONFIG_HOME");
        want.push("GIT_CONFIG_NOSYSTEM".to_string());
        want.sort();
        assert_eq!(names(&env), want);
        assert_eq!(value(&call.env, "GIT_ALLOW_PROTOCOL"), ["http:https:ssh"]);
    }

    #[test]
    fn a_call_that_is_not_one_of_the_eleven_starts_nothing() {
        let mut call = version_call();
        call.args = vec![crate::GitArg::flag("push")];
        let result = RealGit::new().run(&call, &Cancel::new(), &mut |_| {});
        assert!(matches!(result, Err(GitError::NotAllowed(_))), "{result:?}");
    }

    #[test]
    fn a_cancelled_token_starts_nothing() {
        let cancel = Cancel::new();
        cancel.cancel();
        let result = RealGit::new().run(&version_call(), &cancel, &mut |_| {});
        assert!(matches!(result, Err(GitError::Stopped)), "{result:?}");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_clone_call_checks_the_room_before_it_starts_anything() {
        let store = std::env::temp_dir().join(format!("noted-git-room-{}", std::process::id()));
        let calls = Calls::with_lookup(
            &store,
            &ItemId::from_parts(1_700_000_000_000, 7),
            "abc123",
            Mode::Batch,
            &|name| (name == "PATH").then(|| "/usr/bin".into()),
        )
        .expect("calls");
        std::fs::create_dir_all(calls.repos_dir()).expect("repos dir");
        let repo = noted_core::repository::Repository {
            address: "https://example.org/team/repo.git",
            git_ref: None,
            pin: None,
        };
        let call = calls.clone_new(&repo, None, None).expect("clone call");
        let result = RealGit::new().run_with_room(&call, &Cancel::new(), &mut |_| {}, u64::MAX);
        let text = match result {
            Err(GitError::NotAllowed(text)) => text,
            other => panic!("{other:?}"),
        };
        assert!(
            text.starts_with("not enough free space for a clone ("),
            "{text}"
        );
        assert!(!calls.new_dir().exists(), "a clone was started");
        std::fs::remove_dir_all(&store).expect("remove");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_volume_with_too_little_room_refuses_a_clone_with_the_sentence() {
        let mut call = version_call();
        call.dir = std::env::temp_dir();
        let error = check_free_space(&call, u64::MAX).expect_err("no volume has this much room");
        let text = error.to_string();
        assert!(
            text.starts_with("not enough free space for a clone (") && text.contains(" MiB free)"),
            "{text}"
        );
        assert!(matches!(error, GitError::NotAllowed(_)));
        check_free_space(&call, 1).expect("one byte is free");
    }
}
