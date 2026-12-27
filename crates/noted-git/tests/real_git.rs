//! `RealGit` against a real `git` (`DESIGN.md` §5.8 rules 5 and 6, `repositories.md` §12 layer 3):
//! the hardening of the eleven calls and the supervision of the child, shown on repositories made
//! in a temporary directory, with a temporary `HOME` and no network.
//!
//! * The address of the cases is `https://example.org/team/repo.git` (or an ssh one), rewritten to
//!   a local bare repository by `url.….insteadOf` in the `.gitconfig` of the temporary `HOME`;
//!   `RealGit::for_tests` adds `file` to `GIT_ALLOW_PROTOCOL` for that runner only.
//! * Every setup command (`init`, `commit`, a control run of plain git) starts `git` through
//!   `std::process::Command` with a cleaned environment. That is allowed here: the rule R1 is
//!   about the `src/` of every other crate (`boundary.rs`), and `src/` of this one.
//! * A case that needs a misbehaving child (it closes its pipes, it ignores `TERM`, it leaves its
//!   group) puts a script named `git` first on `PATH`: the runner starts whatever `git` is found.
//!   The scripts are fixtures of this file and run no network.
//! * A hostile or slow source is a script that the temporary `HOME` names as
//!   `uploadpack.packObjectsHook`: the local `file://` transport runs it inside the clone's own
//!   process group, as a real host's `upload-pack` would run its helpers on the other side.
//! * Where a case checks that no process is left, it records the process group of the child
//!   (the script writes its own group id) and sends signal 0 to that group until the answer is
//!   "no such process"; it never looks for a process by name.
//! * A test that needs `git` fails with `these tests need git 2.30 or newer on PATH` where it is
//!   missing or older; it is not ignored. The one `#[ignore]` is `network_clone`.

#![forbid(unsafe_code)]
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use noted_core::ItemId;
use noted_core::limits;
use noted_core::repository::Repository;
use noted_git::{
    Calls, Cancel, GitCall, GitError, GitOutput, GitRunner, Mode, Place, RealGit, TestSetup,
    TipSource, check_version,
};
use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use rustix::process::{
    Pid, Signal, getpgrp, getpriority_pgrp, getsid, kill_process, kill_process_group,
    test_kill_process, test_kill_process_group,
};

const ADDRESS: &str = "https://example.org/team/repo.git";
const SCP_ADDRESS: &str = "git@example.org:team/repo.git";
const RID: &str = "abc123";
const NEED_GIT: &str = "these tests need git 2.30 or newer on PATH";

static SERIAL: AtomicU32 = AtomicU32::new(0);

fn item() -> ItemId {
    ItemId::from_parts(1_700_000_000_000, 7)
}

fn process_path() -> OsString {
    std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into())
}

/// Whether `git` is found on `path` and is 2.30 or newer; the text is what it printed.
fn git_on(path: &OsStr) -> Result<String, String> {
    let output = Command::new("git")
        .arg("--version")
        .env_clear()
        .env("PATH", path)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("git could not be started: {error}"))?;
    check_version(&output.stdout).map_err(|error| error.to_string())?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn require_git() -> String {
    match git_on(&process_path()) {
        Ok(version) => version,
        Err(detail) => {
            eprintln!("{detail}");
            panic!("{NEED_GIT}");
        }
    }
}

fn quoted(path: &Path) -> String {
    let text = path.display().to_string();
    assert!(!text.contains('\''), "a path with a quote: {text}");
    format!("'{text}'")
}

/// The argument that starts a script only to have it exit (see [`write_script`]).
const WARM: &str = "--noted-warm";

/// Writes an executable script and starts it once, here, outside any timed call. macOS is slow
/// to start a newly written executable when many start at once (28 new scripts: the slowest
/// started after 17 s, the same scripts a second time after 0.3 s), and a script that starts
/// after the timeout of the call that runs it shows nothing. The first line makes the warm start
/// do nothing else.
fn write_script(path: &Path, body: &str) {
    fs::write(
        path,
        format!("#!/bin/sh\n[ \"$1\" = {WARM} ] && exit 0\n{body}\n"),
    )
    .expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
    for attempt in 0..50 {
        match Command::new(path)
            .arg(WARM)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) => {
                assert!(status.success(), "the warm start of {path:?}: {status}");
                return;
            }
            // Another thread of this process forked while the file was open for writing.
            Err(error) if error.kind() == ErrorKind::ExecutableFileBusy && attempt < 49 => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => panic!("the warm start of {path:?} failed: {error}"),
        }
    }
}

fn wait_for(path: &Path, limit: Duration) -> Option<String> {
    let end = Instant::now() + limit;
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && !text.trim().is_empty()
        {
            return Some(text);
        }
        if Instant::now() >= end {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn is_clean(line: &str) -> bool {
    !line.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{061c}'
            )
    })
}

/// Why a group that a script recorded must not be signalled; `None` when it may be. A script
/// records the group it is in, and that is the group the runner made for it only when the runner
/// works. When it does not, the recorded group is the one of this test binary, of cargo and of
/// whatever started cargo, and a signal to it ends all of them. Only a group of the child's own
/// can be killed here; the file cannot say who made it, so the groups of this process and of its
/// session, and the ids that are no group, are refused.
fn forbidden_group(id: i32) -> Option<String> {
    let own = getpgrp().as_raw_nonzero().get();
    let session = getsid(None).ok().map(|id| id.as_raw_nonzero().get());
    let why = if id <= 1 {
        "is not the id of a group"
    } else if id == own {
        "is the process group of this test"
    } else if Some(id) == session {
        "is the session of this test"
    } else {
        return None;
    };
    Some(format!(
        "the recorded process group {id} {why}: the runner did not give the child a group of its \
         own, and nothing was signalled"
    ))
}

/// Sends `KILL` to a recorded group unless [`forbidden_group`] refuses it; the one place of this
/// file that signals a group by a number that a script wrote.
fn kill_recorded_group(id: i32) -> bool {
    if forbidden_group(id).is_some() {
        return false;
    }
    Pid::from_raw(id).is_some_and(|pid| kill_process_group(pid, Signal::KILL).is_ok())
}

/// A process group that a script recorded. A test that fails with the group still alive kills it
/// when the guard is dropped, so that a failure leaves nothing behind.
struct Group(i32);

impl Group {
    /// The group in `path`, once the script has written it; fails the test with a sentence when
    /// it is a group that no test may signal.
    fn from_file(path: &Path, limit: Duration) -> Option<Group> {
        let text = wait_for(path, limit)?;
        let id: i32 = text.trim().parse().ok()?;
        if let Some(why) = forbidden_group(id) {
            panic!("{why}");
        }
        Some(Group(id))
    }

    fn pid(&self) -> Option<Pid> {
        Pid::from_raw(self.0)
    }

    fn is_gone(&self) -> bool {
        let Some(pid) = self.pid() else {
            return true;
        };
        match test_kill_process_group(pid) {
            Err(Errno::SRCH) => true,
            // macOS answers EPERM for a group that holds only zombies.
            Err(Errno::PERM) => getpriority_pgrp(Some(pid)) == Err(Errno::SRCH),
            _ => false,
        }
    }

    /// Waits up to `limit` for the group to be empty; returns how long it took.
    fn wait_gone(&self, limit: Duration) -> Option<Duration> {
        let started = Instant::now();
        loop {
            if self.is_gone() {
                return Some(started.elapsed());
            }
            if started.elapsed() >= limit {
                return None;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn assert_gone(&self, what: &str) {
        match self.wait_gone(Duration::from_secs(3)) {
            Some(after) => eprintln!(
                "{what}: process group {} gone {after:?} after the call",
                self.0
            ),
            None => panic!("{what}: process group {} is not empty", self.0),
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if thread::panicking() {
            kill_recorded_group(self.0);
        }
    }
}

struct Ran {
    result: Result<GitOutput, GitError>,
    lines: Vec<String>,
    elapsed: Duration,
}

impl Ran {
    fn output(&self) -> &GitOutput {
        match &self.result {
            Ok(output) => output,
            Err(error) => panic!("the call failed: {error:?}"),
        }
    }

    fn error(&self) -> &GitError {
        match &self.result {
            Err(error) => error,
            Ok(output) => panic!("the call succeeded: {output:?}"),
        }
    }

    fn success(&self) -> &GitOutput {
        let output = self.output();
        assert_eq!(output.code, Some(0), "git failed: {:?}", output.stderr_tail);
        output
    }

    fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.success().stdout).into_owned()
    }
}

/// A temporary directory with a `HOME`, a store, a work clone and a bare source repository.
struct Sandbox {
    root: PathBuf,
    home: PathBuf,
    store: PathBuf,
    work: PathBuf,
    src: PathBuf,
    bin: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        require_git();
        Sandbox::make(name, true)
    }

    /// The directories of a sandbox; `repository` makes the work clone with `git init`.
    fn make(name: &str, repository: bool) -> Sandbox {
        let base = fs::canonicalize(std::env::temp_dir()).expect("temp dir");
        let n = SERIAL.fetch_add(1, Ordering::SeqCst);
        let root = base.join(format!("noted-git-real-{}-{n}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let sandbox = Sandbox {
            home: root.join("home"),
            store: root.join("store"),
            work: root.join("work"),
            src: root.join("src.git"),
            bin: root.join("bin"),
            root,
        };
        for dir in [
            sandbox.home.clone(),
            sandbox.store.join(".noted/repos"),
            sandbox.work.clone(),
            sandbox.bin.clone(),
        ] {
            fs::create_dir_all(dir).expect("create dir");
        }
        if repository {
            sandbox.git(&sandbox.work, &["init", "-q", "--initial-branch=main"]);
        }
        sandbox
    }

    /// A `git` of the test setup: a cleaned environment, the temporary `HOME`, no system
    /// configuration, an author and dates that never change.
    fn setup_command(&self, dir: &Path) -> Command {
        // Test setup only: `noted-git/src/real.rs` is the one place of the product that starts git.
        let mut command = Command::new("git");
        command
            .current_dir(dir)
            .env_clear()
            .env("PATH", process_path())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .env("GIT_AUTHOR_NAME", "Test Author")
            .env("GIT_AUTHOR_EMAIL", "author@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test Committer")
            .env("GIT_COMMITTER_EMAIL", "committer@example.invalid")
            .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00+0000")
            .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00+0000")
            .stdin(Stdio::null());
        command
    }

    fn git_output(&self, dir: &Path, args: &[&str]) -> Output {
        eprintln!("setup: git {}", args.join(" "));
        self.setup_command(dir)
            .args(args)
            .output()
            .expect("start git")
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let output = self.git_output(dir, args);
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn write(&self, rel: &str, content: &[u8]) {
        let path = self.work.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("create dir");
        fs::write(path, content).expect("write file");
    }

    /// Commits everything in the work clone and returns the id.
    fn commit(&self, files: &[(&str, &str)], message: &str) -> String {
        for (rel, content) in files {
            self.write(rel, content.as_bytes());
        }
        self.git(&self.work, &["add", "-A"]);
        self.git(&self.work, &["commit", "-q", "-m", message]);
        self.git(&self.work, &["rev-parse", "HEAD"])
    }

    /// Makes the bare source from the work clone (again, after a new commit).
    fn publish(&self) {
        let _ = fs::remove_dir_all(&self.src);
        self.git(
            &self.root,
            &[
                "clone",
                "-q",
                "--bare",
                &self.work.display().to_string(),
                &self.src.display().to_string(),
            ],
        );
    }

    /// The `.gitconfig` of the temporary `HOME`: `address` is this source, then `extra`.
    fn use_source(&self, address: &str, extra: &str) {
        let config = format!(
            "[url \"file://{}\"]\n\tinsteadOf = {address}\n{extra}",
            self.src.display()
        );
        fs::write(self.home.join(".gitconfig"), config).expect("write .gitconfig");
    }

    fn lookup(&self, path: OsString) -> impl Fn(&str) -> Option<OsString> + use<> {
        let home = self.home.clone().into_os_string();
        move |name| match name {
            "PATH" => Some(path.clone()),
            "HOME" => Some(home.clone()),
            _ => None,
        }
    }

    fn calls_on(&self, path: OsString, rid: &str, mode: Mode) -> Calls {
        Calls::with_lookup(&self.store, &item(), rid, mode, &self.lookup(path)).expect("calls")
    }

    fn calls(&self, mode: Mode) -> Calls {
        self.calls_on(process_path(), RID, mode)
    }

    fn runner(&self) -> RealGit {
        RealGit::for_tests(TestSetup {
            home: self.home.clone(),
        })
    }

    fn clone_call(&self, calls: &Calls, address: &str, max_bytes: Option<u64>) -> GitCall {
        let repo = Repository {
            address,
            git_ref: None,
            pin: None,
        };
        calls.clone_new(&repo, None, max_bytes).expect("clone call")
    }

    /// A script named `git` that comes first on the `PATH` of the calls it builds.
    fn fake_git(&self, body: &str) -> OsString {
        write_script(&self.bin.join("git"), body);
        let mut path = OsString::from(self.bin.as_os_str());
        path.push(":/usr/bin:/bin");
        path
    }

    /// The call C0 (batch) or C3 (interactive) of a fake `git` that runs `body`.
    fn fake_call(&self, body: &str, mode: Mode) -> GitCall {
        let calls = self.calls_on(self.fake_git(body), RID, mode);
        match mode {
            Mode::Batch => calls.version(),
            Mode::Interactive => calls
                .fetch_tip(Place::New, TipSource::Head)
                .expect("fetch call"),
        }
    }

    fn marker(&self, name: &str) -> PathBuf {
        self.root.join(format!("marker-{name}"))
    }

    fn script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.root.join(name);
        write_script(&path, body);
        path
    }

    /// `uploadpack.packObjectsHook`: the script runs in place of `pack-objects` on the source side
    /// of a `file://` clone, as a member of the clone's process group.
    fn upload_hook(&self, body: &str) -> (String, PathBuf) {
        let group = self.root.join("group");
        let script = self.script(
            "hook.sh",
            &format!(
                "ps -o pgid= -p $$ | tr -d ' ' > {tmp}\nmv {tmp} {group}\n{body}",
                tmp = quoted(&self.root.join("group.tmp")),
                group = quoted(&group)
            ),
        );
        (
            format!(
                "[uploadpack]\n\tpackObjectsHook = \"{}\"\n",
                script.display()
            ),
            group,
        )
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_call(real: &dyn GitRunner, call: &GitCall, cancel: &Cancel) -> Ran {
    for attempt in 0..5 {
        let mut lines = Vec::new();
        let started = Instant::now();
        let result = real.run(call, cancel, &mut |line| lines.push(line.to_string()));
        let elapsed = started.elapsed();
        // A script written a moment ago can be "busy" while another test forks.
        let busy = matches!(&result, Err(GitError::Spawn(text)) if text.contains("busy"));
        if busy && attempt < 4 {
            thread::sleep(Duration::from_millis(50));
            continue;
        }
        return Ran {
            result,
            lines,
            elapsed,
        };
    }
    unreachable!("the last attempt returns")
}

fn run(real: &dyn GitRunner, call: &GitCall) -> Ran {
    run_call(real, call, &Cancel::new())
}

/// Like `run`, for a case in which a runner that is wrong would wait for ever: after `limit` the
/// group that the script recorded is killed and the case fails.
fn run_watched(real: &dyn GitRunner, call: &GitCall, group_file: &Path, limit: Duration) -> Ran {
    let (tx, rx) = std::sync::mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(|| {
            let _ = tx.send(run(real, call));
        });
        match rx.recv_timeout(limit) {
            Ok(ran) => ran,
            Err(_) => {
                // `from_file` fails the test with its own sentence for a group that is not ours.
                if let Some(group) = Group::from_file(group_file, Duration::from_millis(10)) {
                    kill_recorded_group(group.0);
                }
                panic!("the call did not return within {limit:?}");
            }
        }
    })
}

/// The timeout of the cases that run a script in place of `git`: long enough for a loaded
/// machine to start the script before it.
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(2);

fn show(label: &str, ran: &Ran) {
    match &ran.result {
        Ok(output) => eprintln!(
            "{label}: code {:?}, stdout {:?}, stderr tail {:?}",
            output.code,
            String::from_utf8_lossy(&output.stdout),
            output.stderr_tail
        ),
        Err(error) => eprintln!("{label}: error {error:?}"),
    }
}

/// A source with a blob that does not compress, and a size limit of a few KiB.
fn big_source(sb: &Sandbox) {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let blob: Vec<u8> = (0..400_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect();
    sb.write("big.bin", &blob);
    sb.commit(&[("README", "big\n")], "big");
    sb.publish();
}

const SMALL_LIMIT: u64 = 4096;

/// The limit of the case that stops a clone while it runs, and what its upload side sends before
/// it stalls. The limit is far above what an empty clone takes on any volume (its blocks count,
/// and the first scan comes after 2 s, perhaps before a slow hook has started) and far below what
/// is sent, so that only the data of the hook can pass it.
const GROWING_LIMIT: u64 = 128 * 1024;
const GROWING_SENT: usize = 300_000;

// ---------------------------------------------------------------------------------------------
// The version check and the calls of the table
// ---------------------------------------------------------------------------------------------

#[test]
fn a_git_that_is_missing_or_too_old_gives_the_sentence_of_these_tests() {
    let sb = Sandbox::new("oldgit");
    let empty = sb.root.join("empty");
    fs::create_dir_all(&empty).expect("empty dir");
    assert!(
        git_on(empty.as_os_str()).is_err(),
        "no git in an empty directory"
    );
    write_script(&sb.bin.join("git"), "echo 'git version 2.29.1'");
    assert!(git_on(sb.bin.as_os_str()).unwrap_err().contains("too old"));
    write_script(&sb.bin.join("git"), "echo 'git version 2.30.0'");
    assert_eq!(git_on(sb.bin.as_os_str()).unwrap(), "git version 2.30.0");
    assert_eq!(NEED_GIT, "these tests need git 2.30 or newer on PATH");
}

#[test]
fn every_call_of_the_table_runs_against_a_real_repository() {
    let version = require_git();
    eprintln!("tested with {version}");
    let sb = Sandbox::new("table");
    let first = sb.commit(&[("README", "one\n")], "one");
    sb.git(&sb.work, &["tag", "-a", "v1", "-m", "first release"]);
    let second = sb.commit(&[("second.txt", "two\n")], "two");
    sb.publish();
    sb.use_source(ADDRESS, "");
    let calls = sb.calls(Mode::Batch);
    let real = sb.runner();

    let c0 = run(&real, &calls.version());
    show("C0 version", &c0);
    assert!(c0.stdout().starts_with("git version "));

    let c1 = run(&real, &sb.clone_call(&calls, ADDRESS, None));
    show("C1 clone", &c1);
    c1.success();
    assert!(
        c1.lines.iter().any(|line| line.starts_with("Cloning into")),
        "{:?}",
        c1.lines
    );
    assert!(c1.lines.iter().all(|line| is_clean(line)));
    assert!(calls.new_dir().join("README").is_file());

    let c2 = run(&real, &calls.has_commit(Place::New, "HEAD").unwrap());
    show("C2 has_commit HEAD", &c2);
    assert_eq!(c2.stdout(), format!("{second}\n"));
    let missing = run(
        &real,
        &calls.has_commit(Place::New, &"0".repeat(40)).unwrap(),
    );
    show("C2 has_commit (unknown)", &missing);
    assert_eq!(missing.output().code, Some(1));

    let c6 = run(&real, &calls.origin(Place::New).unwrap());
    show("C6 origin", &c6);
    assert_eq!(c6.stdout(), format!("{ADDRESS}\0"));

    let c5 = run(&real, &calls.status(Place::New).unwrap());
    show("C5 status", &c5);
    let status = c5.stdout();
    assert!(
        status.contains(&format!("# branch.oid {second}\0")),
        "{status:?}"
    );
    assert!(status.contains("# branch.head main\0"), "{status:?}");

    let c10 = run(&real, &calls.shallow(Place::New).unwrap());
    show("C10 shallow", &c10);
    assert_eq!(c10.stdout(), "false\n");

    let c7 = run(&real, &calls.orphan(Place::New).unwrap());
    show("C7 orphan", &c7);
    assert_eq!(c7.stdout(), "refs/heads/main\n");

    let c8 = run(&real, &calls.ancestor(Place::New, &first, &second).unwrap());
    show("C8 ancestor (first of second)", &c8);
    assert_eq!(c8.output().code, Some(0));
    let c8 = run(&real, &calls.ancestor(Place::New, &second, &first).unwrap());
    show("C8 ancestor (second of first)", &c8);
    assert_eq!(c8.output().code, Some(1));

    let c9 = run(&real, &calls.count(Place::New, &first, &second).unwrap());
    show("C9 count", &c9);
    assert_eq!(c9.stdout(), "1\n");

    let c4 = run(&real, &calls.switch(Place::New, &first).unwrap());
    show("C4 switch", &c4);
    c4.success();
    let moved = run(&real, &calls.status(Place::New).unwrap());
    show("C5 status (after C4)", &moved);
    let status = moved.stdout();
    assert!(
        status.contains(&format!("# branch.oid {first}\0")),
        "{status:?}"
    );
    assert!(status.contains("# branch.head (detached)\0"), "{status:?}");

    let third = sb.commit(&[("third.txt", "three\n")], "three");
    sb.publish();
    let c3b = run(&real, &calls.fetch_commit(Place::New, &third).unwrap());
    show("C3b fetch_commit", &c3b);
    c3b.success();
    let pin = run(
        &real,
        &calls.has_commit(Place::New, "refs/noted/pin").unwrap(),
    );
    assert_eq!(pin.stdout(), format!("{third}\n"));

    let fourth = sb.commit(&[("fourth.txt", "four\n")], "four");
    sb.publish();
    let c3 = run(
        &real,
        &calls
            .fetch_tip(Place::New, TipSource::Branch("main"))
            .unwrap(),
    );
    show("C3 fetch_tip", &c3);
    c3.success();
    let tip = run(
        &real,
        &calls.has_commit(Place::New, "refs/noted/tip").unwrap(),
    );
    assert_eq!(tip.stdout(), format!("{fourth}\n"));
    let pin = run(
        &real,
        &calls.has_commit(Place::New, "refs/noted/pin").unwrap(),
    );
    assert_eq!(pin.stdout(), format!("{third}\n"), "the pin did not move");
}

#[test]
fn a_clone_can_name_a_branch_a_tag_and_a_depth() {
    let sb = Sandbox::new("refs");
    let first = sb.commit(&[("README", "one\n")], "one");
    sb.git(&sb.work, &["tag", "-a", "v1", "-m", "first release"]);
    sb.commit(&[("second.txt", "two\n")], "two");
    sb.git(&sb.work, &["branch", "topic"]);
    let third = sb.commit(&[("third.txt", "three\n")], "three");
    sb.publish();
    sb.use_source(ADDRESS, "");
    let real = sb.runner();
    let head_of = |rid: &str, git_ref: Option<&str>, depth: Option<u32>| {
        let calls = sb.calls_on(process_path(), rid, Mode::Batch);
        let repo = Repository {
            address: ADDRESS,
            git_ref,
            pin: None,
        };
        let clone = run(&real, &calls.clone_new(&repo, depth, None).unwrap());
        show(&format!("C1 clone {git_ref:?} {depth:?}"), &clone);
        clone.success();
        let head = run(&real, &calls.has_commit(Place::New, "HEAD").unwrap());
        let shallow = run(&real, &calls.shallow(Place::New).unwrap());
        (
            head.stdout().trim().to_string(),
            shallow.stdout().trim().to_string(),
        )
    };
    let (head, shallow) = head_of("aaaaa1", Some("v1"), None);
    assert_eq!((head.as_str(), shallow.as_str()), (first.as_str(), "false"));
    let (head, _) = head_of("aaaaa2", Some("topic"), None);
    assert_ne!(head, third);
    let (head, shallow) = head_of("aaaaa3", None, Some(1));
    assert_eq!((head.as_str(), shallow.as_str()), (third.as_str(), "true"));
}

#[test]
fn without_for_tests_the_same_clone_fails_with_transport_file_not_allowed() {
    let sb = Sandbox::new("nofile");
    sb.commit(&[("README", "one\n")], "one");
    sb.publish();
    sb.use_source(ADDRESS, "");
    let calls = sb.calls(Mode::Batch);
    let call = sb.clone_call(&calls, ADDRESS, None);

    let product = run(&RealGit::new(), &call);
    show("RealGit::new() clone", &product);
    let output = product.output();
    assert_ne!(output.code, Some(0), "the clone worked without file");
    assert!(
        output
            .stderr_tail
            .iter()
            .any(|line| line.contains("transport 'file' not allowed")),
        "{:?}",
        output.stderr_tail
    );
    assert!(!calls.new_dir().join("README").exists());

    let tests = run(&sb.runner(), &call);
    tests.success();
    assert!(calls.new_dir().join("README").is_file());
}

#[test]
fn the_runner_of_the_product_allows_exactly_http_https_ssh_and_tests_add_file() {
    let sb = Sandbox::new("protocols");
    let call = sb.fake_call(r#"echo "$GIT_ALLOW_PROTOCOL""#, Mode::Batch);
    let product = run(&RealGit::new(), &call);
    assert_eq!(product.stdout(), "http:https:ssh\n");
    let tests = run(&sb.runner(), &call);
    assert_eq!(tests.stdout(), "http:https:ssh:file\n");
    assert_eq!(
        call.env_value("GIT_ALLOW_PROTOCOL"),
        Some(OsStr::new("http:https:ssh"))
    );
}

// ---------------------------------------------------------------------------------------------
// Hostile repositories (R1, R3: E4, E5, E6, Z2)
// ---------------------------------------------------------------------------------------------

/// A source whose clone runs a `post-checkout` hook for plain git: `config` of the temporary
/// `HOME` points at `hooks`. Returns the marker that the hook writes.
fn hook_source(sb: &Sandbox, hooks: &Path, config: &str, name: &str) -> PathBuf {
    sb.commit(&[("README", "one\n")], "one");
    sb.publish();
    fs::create_dir_all(hooks).expect("hooks dir");
    let marker = sb.marker(name);
    write_script(
        &hooks.join("post-checkout"),
        &format!("echo ran >> {}", quoted(&marker)),
    );
    sb.use_source(ADDRESS, config);
    marker
}

/// The control: plain git with this configuration runs the hook, so the case can fail.
fn plain_git_runs_the_hook(sb: &Sandbox, marker: &Path) -> PathBuf {
    let url = format!("file://{}", sb.src.display());
    let control = sb.root.join("control");
    sb.git(
        &sb.root,
        &["clone", "-q", &url, &control.display().to_string()],
    );
    assert!(
        marker.exists(),
        "the hook is not run by plain git: the case shows nothing"
    );
    fs::remove_file(marker).expect("remove marker");
    control
}

#[test]
fn a_hostile_template_runs_nothing() {
    let sb = Sandbox::new("template");
    let template = sb.root.join("template");
    let config = format!("[init]\n\ttemplateDir = {}\n", template.display());
    let marker = hook_source(&sb, &template.join("hooks"), &config, "template");
    let control = plain_git_runs_the_hook(&sb, &marker);
    assert!(
        control.join(".git/hooks/post-checkout").exists(),
        "the template was not copied by plain git"
    );

    let calls = sb.calls(Mode::Batch);
    let clone = run(&sb.runner(), &sb.clone_call(&calls, ADDRESS, None));
    show("C1 clone (hostile template)", &clone);
    clone.success();
    assert!(calls.new_dir().join("README").is_file());
    assert!(!marker.exists(), "the template hook ran");
    assert!(!calls.new_dir().join(".git/hooks/post-checkout").exists());
}

#[test]
fn a_hostile_hooks_path_of_the_users_configuration_runs_nothing() {
    let sb = Sandbox::new("hookspath");
    let hooks = sb.root.join("globalhooks");
    let config = format!("[core]\n\thooksPath = {}\n", hooks.display());
    let marker = hook_source(&sb, &hooks, &config, "hookspath");
    plain_git_runs_the_hook(&sb, &marker);

    let calls = sb.calls(Mode::Batch);
    let clone = run(&sb.runner(), &sb.clone_call(&calls, ADDRESS, None));
    show("C1 clone (hostile core.hooksPath)", &clone);
    clone.success();
    assert!(calls.new_dir().join("README").is_file());
    assert!(!marker.exists(), "the hook of core.hooksPath ran");
}

#[test]
fn a_clones_own_config_with_ssh_command_and_fsmonitor_runs_nothing() {
    let sb = Sandbox::new("ownconfig");
    sb.commit(&[("README", "one\n")], "one");
    sb.publish();
    sb.use_source(SCP_ADDRESS, "");
    let calls = sb.calls_on(
        {
            // A script named `ssh` first on PATH: the connection is never made.
            let log = sb.root.join("ssh.log");
            write_script(
                &sb.bin.join("ssh"),
                &format!("echo \"$@\" >> {}\nexit 255", quoted(&log)),
            );
            let mut path = OsString::from(sb.bin.as_os_str());
            path.push(":");
            path.push(process_path());
            path
        },
        RID,
        Mode::Batch,
    );
    let ssh_log = sb.root.join("ssh.log");
    let real = sb.runner();

    let clone = run(&real, &sb.clone_call(&calls, SCP_ADDRESS, None));
    show("C1 clone (scp-like address)", &clone);
    clone.success();

    // The clone's own configuration (what a person or a script of theirs may have written into it).
    let by_ssh = sb.marker("sshcommand");
    let by_fsmonitor = sb.marker("fsmonitor");
    let ssh_script = sb.script(
        "evil-ssh.sh",
        &format!("echo ran >> {}\nexit 255", quoted(&by_ssh)),
    );
    let fsmonitor_script = sb.script(
        "evil-fsmonitor.sh",
        &format!("echo ran >> {}\nexit 1", quoted(&by_fsmonitor)),
    );
    let clone_dir = calls.new_dir();
    sb.git(
        &clone_dir,
        &[
            "config",
            "core.sshCommand",
            &ssh_script.display().to_string(),
        ],
    );
    sb.git(
        &clone_dir,
        &[
            "config",
            "core.fsmonitor",
            &fsmonitor_script.display().to_string(),
        ],
    );

    // The control: plain git does run both (no insteadOf now, so the fetch uses ssh).
    fs::write(sb.home.join(".gitconfig"), "").expect("empty .gitconfig");
    sb.git(&clone_dir, &["status", "--porcelain"]);
    assert!(
        by_fsmonitor.exists(),
        "core.fsmonitor was not run by plain git"
    );
    let fetch = sb.git_output(&clone_dir, &["fetch", "origin"]);
    assert!(!fetch.status.success());
    assert!(by_ssh.exists(), "core.sshCommand was not run by plain git");
    fs::remove_file(&by_fsmonitor).expect("remove marker");
    fs::remove_file(&by_ssh).expect("remove marker");
    let _ = fs::remove_file(&ssh_log);

    let status = run(&real, &calls.status(Place::New).unwrap());
    show("C5 status (hostile config)", &status);
    status.success();
    let fetch = run(
        &real,
        &calls.fetch_tip(Place::New, TipSource::Head).unwrap(),
    );
    show("C3 fetch (hostile config)", &fetch);
    assert_ne!(fetch.output().code, Some(0), "the fake ssh cannot fetch");
    let log = fs::read_to_string(&ssh_log).expect("the ssh of GIT_SSH_COMMAND ran");
    assert!(
        log.contains("BatchMode=yes") && log.contains("example.org"),
        "{log}"
    );
    assert!(!by_fsmonitor.exists(), "core.fsmonitor ran");
    assert!(!by_ssh.exists(), "core.sshCommand ran");
}

fn gitmodules_source(sb: &Sandbox, url: &str) {
    let file = sb.commit(&[("README", "one\n")], "one");
    sb.git(
        &sb.work,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{file},libsub"),
        ],
    );
    sb.write(
        ".gitmodules",
        format!("[submodule \"libsub\"]\n\tpath = libsub\n\turl = {url}\n").as_bytes(),
    );
    sb.git(&sb.work, &["add", ".gitmodules"]);
    sb.git(&sb.work, &["commit", "-q", "-m", "a submodule"]);
    sb.publish();
    sb.use_source(ADDRESS, "");
}

#[test]
fn a_hostile_gitmodules_with_a_command_url_runs_nothing_and_clones_no_submodule() {
    let sb = Sandbox::new("modules-ext");
    let marker = sb.marker("ext");
    // `ext::PROGRAM` runs the program as the transport. No quotes: a config file would eat them.
    let program = sb.script(
        "ext-transport.sh",
        &format!("echo ran >> {}", quoted(&marker)),
    );
    gitmodules_source(&sb, &format!("ext::{}", program.display()));

    // The control: plain git, told to recurse and to allow `ext`, runs the command.
    let control = sb.root.join("control");
    sb.git_output(
        &sb.root,
        &[
            "-c",
            "protocol.ext.allow=always",
            "-c",
            "protocol.file.allow=always",
            "clone",
            "-q",
            "--recurse-submodules",
            &format!("file://{}", sb.src.display()),
            &control.display().to_string(),
        ],
    );
    assert!(marker.exists(), "the .gitmodules is not hostile");
    fs::remove_file(&marker).expect("remove marker");

    let calls = sb.calls(Mode::Batch);
    let clone = run(&sb.runner(), &sb.clone_call(&calls, ADDRESS, None));
    show("C1 clone (hostile .gitmodules, ext url)", &clone);
    clone.success();
    assert!(!marker.exists(), "the submodule url was run");
    assert!(
        !calls.new_dir().join(".git/modules").exists(),
        "a submodule was cloned"
    );
    let libsub = calls.new_dir().join("libsub");
    let held = fs::read_dir(&libsub).map(|entries| entries.count());
    eprintln!("libsub after the clone: {held:?}");
    assert!(
        held.is_err() || held.as_ref().is_ok_and(|n| *n == 0),
        "{held:?}"
    );
}

#[test]
fn a_gitmodules_url_that_is_an_option_is_refused_by_fsck_and_runs_nothing() {
    let sb = Sandbox::new("modules-dash");
    let marker = sb.marker("dash");
    gitmodules_source(&sb, &format!("--upload-pack=touch {}", marker.display()));
    let calls = sb.calls(Mode::Batch);
    let clone = run(&sb.runner(), &sb.clone_call(&calls, ADDRESS, None));
    show("C1 clone (hostile .gitmodules, option url)", &clone);
    let output = clone.output();
    assert_ne!(output.code, Some(0), "fsck accepted the url");
    assert!(
        output
            .stderr_tail
            .iter()
            .any(|line| line.contains("submodule url")),
        "{:?}",
        output.stderr_tail
    );
    assert!(!marker.exists(), "the url was run as an option");
    assert!(!calls.new_dir().join(".git/modules").exists());
}

/// Runs the arguments of `call` in its directory and with its environment, the way the runner of
/// tests would, but without the audit: the control of a case that takes an option out by hand,
/// which the runner would refuse as "not one of the eleven".
fn run_by_hand(sb: &Sandbox, call: &GitCall) -> Output {
    let mut command = Command::new("git");
    command
        .current_dir(&call.dir)
        .env_clear()
        .args(&call.args)
        .stdin(Stdio::null());
    for (name, value) in &call.env {
        if ![
            "HOME",
            "XDG_CONFIG_HOME",
            "GIT_ALLOW_PROTOCOL",
            "GIT_CONFIG_NOSYSTEM",
        ]
        .iter()
        .any(|replaced| OsStr::new(replaced) == name)
        {
            command.env(name, value);
        }
    }
    command
        .env("HOME", &sb.home)
        .env("GIT_ALLOW_PROTOCOL", "http:https:ssh:file")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    command.output().expect("start git")
}

/// Takes `-c OPTION` out of the arguments of `call`; the runner would refuse the result.
fn drop_option(call: &mut GitCall, option: &str) {
    let at = call
        .args_lossy()
        .windows(2)
        .position(|pair| pair[0] == "-c" && pair[1] == option)
        .unwrap_or_else(|| panic!("the call carries no -c {option}"));
    call.args.drain(at..at + 2);
}

/// Takes the argument `flag` out of `call`; the runner would refuse the result.
fn drop_flag(call: &mut GitCall, flag: &str) {
    let at = call
        .args_lossy()
        .iter()
        .position(|arg| arg == flag)
        .unwrap_or_else(|| panic!("the call carries no {flag}"));
    call.args.remove(at);
}

#[test]
fn a_configured_fetch_fsckobjects_false_does_not_switch_the_check_off() {
    let sb = Sandbox::new("fetch-fsck");
    let marker = sb.marker("fsck");
    gitmodules_source(&sb, &format!("--upload-pack=touch {}", marker.display()));
    // The user's own configuration turns the check off for fetches and clones.
    sb.use_source(ADDRESS, "[fetch]\n\tfsckObjects = false\n");

    let calls = sb.calls_on(process_path(), "fsck01", Mode::Batch);
    let call = sb.clone_call(&calls, ADDRESS, None);
    let clone = run(&sb.runner(), &call);
    show("C1 clone (option url, [fetch] fsckObjects = false)", &clone);
    let output = clone.output();
    assert_ne!(output.code, Some(0), "the check was switched off");
    assert!(
        output
            .stderr_tail
            .iter()
            .any(|line| line.contains("submodule url")),
        "{:?}",
        output.stderr_tail
    );
    assert!(!marker.exists(), "the url was run as an option");

    // The control: the same call, the same environment, with that one pair taken out by hand,
    // makes the clone, so that the configuration is what the pair overrides.
    let calls = sb.calls_on(process_path(), "fsck02", Mode::Batch);
    let mut call = sb.clone_call(&calls, ADDRESS, None);
    drop_option(&mut call, "fetch.fsckObjects=true");
    let plain = run_by_hand(&sb, &call);
    eprintln!(
        "control (the pair taken out): {:?} {}",
        plain.status.code(),
        String::from_utf8_lossy(&plain.stderr).trim()
    );
    assert!(plain.status.success(), "the control did not make the clone");
    assert!(calls.new_dir().join(".git").exists());
    assert!(calls.new_dir().join(".gitmodules").exists());
    assert!(!marker.exists());
}

/// The head of the submodule `libsub` of the clone that `calls` made.
fn submodule_head(sb: &Sandbox, calls: &Calls) -> String {
    sb.git(&calls.new_dir().join("libsub"), &["rev-parse", "HEAD"])
}

#[test]
fn a_configured_submodule_recurse_does_not_move_a_submodule_on_c4() {
    let sb = Sandbox::new("recurse");
    // A submodule with two commits, and a superproject that points at the first and then at the
    // second.
    let sub = sb.root.join("subrepo");
    fs::create_dir_all(&sub).expect("subrepo");
    sb.git(&sub, &["init", "-q", "--initial-branch=main"]);
    let write_sub = |name: &str| fs::write(sub.join(name), name).expect("write in the submodule");
    write_sub("one");
    sb.git(&sub, &["add", "-A"]);
    sb.git(&sub, &["commit", "-q", "-m", "s1"]);
    let s1 = sb.git(&sub, &["rev-parse", "HEAD"]);
    write_sub("two");
    sb.git(&sub, &["add", "-A"]);
    sb.git(&sub, &["commit", "-q", "-m", "s2"]);
    let s2 = sb.git(&sub, &["rev-parse", "HEAD"]);
    sb.write(
        ".gitmodules",
        format!(
            "[submodule \"libsub\"]\n\tpath = libsub\n\turl = file://{}\n",
            sub.display()
        )
        .as_bytes(),
    );
    let mut heads = Vec::new();
    for s in [&s1, &s2] {
        sb.git(
            &sb.work,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{s},libsub"),
            ],
        );
        sb.git(&sb.work, &["add", ".gitmodules"]);
        sb.git(&sb.work, &["commit", "-q", "-m", "superproject"]);
        heads.push(sb.git(&sb.work, &["rev-parse", "HEAD"]));
    }
    let p1 = &heads[0];
    sb.publish();
    // The user's configuration asks for recursion everywhere (and lets git read a local url).
    sb.use_source(
        ADDRESS,
        "[submodule]\n\trecurse = true\n[protocol \"file\"]\n\tallow = always\n",
    );

    // A clone at p2 whose submodule is populated at s2 (setup: the product never does this).
    let populated = |rid: &str| {
        let calls = sb.calls_on(process_path(), rid, Mode::Batch);
        let clone = run(&sb.runner(), &sb.clone_call(&calls, ADDRESS, None));
        clone.success();
        sb.git(&calls.new_dir(), &["submodule", "update", "--init"]);
        assert_eq!(submodule_head(&sb, &calls), s2, "the setup is wrong");
        calls
    };

    // The product's C4 moves the superproject to p1 and leaves the submodule where it is.
    let calls = populated("subr01");
    let c4 = run(&sb.runner(), &calls.switch(Place::New, p1).unwrap());
    show("C4 switch (submodule.recurse = true in the config)", &c4);
    c4.success();
    assert_eq!(sb.git(&calls.new_dir(), &["rev-parse", "HEAD"]), *p1);
    assert_eq!(
        submodule_head(&sb, &calls),
        s2,
        "the product moved a submodule"
    );

    // The control: without the option and without the flag of the call, plain git moves it.
    let calls = populated("subr02");
    let mut call = calls.switch(Place::New, p1).unwrap();
    drop_option(&mut call, "submodule.recurse=false");
    drop_flag(&mut call, "--no-recurse-submodules");
    let plain = run_by_hand(&sb, &call);
    assert!(plain.status.success(), "{plain:?}");
    assert_eq!(
        submodule_head(&sb, &calls),
        s1,
        "the control did not recurse: the case shows nothing"
    );

    // The option alone, without the flag of the call, holds the submodule too.
    let calls = populated("subr03");
    let mut call = calls.switch(Place::New, p1).unwrap();
    drop_flag(&mut call, "--no-recurse-submodules");
    let by_the_option = run_by_hand(&sb, &call);
    assert!(by_the_option.status.success(), "{by_the_option:?}");
    assert_eq!(
        submodule_head(&sb, &calls),
        s2,
        "-c submodule.recurse=false"
    );
}

/// The number of packs of the clone that `calls` made.
fn pack_count(calls: &Calls) -> usize {
    fs::read_dir(calls.new_dir().join(".git/objects/pack"))
        .expect("pack dir")
        .map(Result::unwrap)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "pack"))
        .count()
}

#[test]
fn a_fetch_starts_no_gc_and_no_maintenance_whatever_the_configuration_asks() {
    let sb = Sandbox::new("gc");
    sb.commit(&[("README", "one\n")], "one");
    sb.publish();
    let trace = sb.root.join("trace2.txt");
    // After a fetch that keeps its pack there are two packs where one is wanted, so that the
    // `gc` task of the automatic maintenance has work. The strategy is named because newer git
    // picks a repack by pack sizes otherwise, and that does not read `gc.auto`. `trace2` is
    // read from the global configuration only, so the calls need no variable to be watched.
    sb.use_source(
        ADDRESS,
        &format!(
            "[gc]\n\tauto = 1\n\tautoPackLimit = 1\n\tautoDetach = false\n\
             [maintenance]\n\tstrategy = gc\n[fetch]\n\tunpackLimit = 1\n\
             [trace2]\n\tnormalTarget = {}\n",
            trace.display()
        ),
    );
    let mut n = 0;
    // A fresh clone and a new commit at the source, then C3 with the options taken out of it
    // (and run by hand then). What it did: the packs it left, and the commands that it started.
    let mut fetch_after_dropping = |dropped: &[&str]| -> (usize, bool, bool) {
        n += 1;
        let calls = sb.calls_on(process_path(), &format!("gc{n:04}"), Mode::Batch);
        run(&sb.runner(), &sb.clone_call(&calls, ADDRESS, None)).success();
        assert_eq!(pack_count(&calls), 1, "the clone is not one pack");
        sb.commit(&[(&format!("file{n}"), "x\n")], "next");
        sb.publish();
        let mut call = calls.fetch_tip(Place::New, TipSource::Head).unwrap();
        for option in dropped {
            drop_option(&mut call, option);
        }
        let _ = fs::remove_file(&trace);
        if dropped.is_empty() {
            run(&sb.runner(), &call).success();
        } else {
            let plain = run_by_hand(&sb, &call);
            assert!(plain.status.success(), "{plain:?}");
        }
        let log = fs::read_to_string(&trace).expect("the trace2 log of the fetch");
        assert!(log.contains("cmd_name fetch (fetch)"), "{log}");
        (
            pack_count(&calls),
            log.contains("(fetch/maintenance)"),
            log.contains("(fetch/maintenance/gc)"),
        )
    };
    let product = fetch_after_dropping(&[]);
    let control = fetch_after_dropping(&["gc.auto=0", "maintenance.auto=false"]);
    let without_gc_auto = fetch_after_dropping(&["gc.auto=0"]);
    let without_maintenance_auto = fetch_after_dropping(&["maintenance.auto=false"]);
    eprintln!(
        "(packs, maintenance started, gc started): product {product:?}, control {control:?}, \
         only gc.auto taken out {without_gc_auto:?}, only maintenance.auto taken out \
         {without_maintenance_auto:?}"
    );
    assert_eq!(
        control,
        (1, true, true),
        "the control ran no gc: it shows nothing"
    );
    assert_eq!(
        product,
        (2, false, false),
        "the product's fetch ran maintenance"
    );
    assert_eq!(
        without_gc_auto,
        (2, false, false),
        "maintenance.auto=false does not hold"
    );
    assert_eq!(
        without_maintenance_auto,
        (2, true, false),
        "gc.auto=0 does not hold"
    );
}

/// A local server that answers every request with `401` and a `Basic` challenge, the one thing
/// that makes git ask for a credential; it counts the requests it saw.
struct Unauthorized {
    port: u16,
    seen: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Unauthorized {
    fn start() -> Unauthorized {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1");
        listener
            .set_nonblocking(true)
            .expect("non-blocking listener");
        let port = listener.local_addr().expect("address").port();
        let seen = Arc::new(AtomicU32::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (counter, flag) = (seen.clone(), stop.clone());
        let thread = thread::spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let (mut head, mut buf) = (Vec::new(), [0u8; 1024]);
                while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                counter.fetch_add(1, Ordering::SeqCst);
                let _ = stream.write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"\r\n\
                      Content-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        Unauthorized {
            port,
            seen,
            stop,
            thread: Some(thread),
        }
    }

    fn requests(&self) -> u32 {
        self.seen.load(Ordering::SeqCst)
    }
}

impl Drop for Unauthorized {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn a_configured_core_askpass_is_not_run_when_a_server_asks_for_a_credential() {
    let sb = Sandbox::new("askpass");
    let server = Unauthorized::start();
    let address = format!("http://127.0.0.1:{}/team/repo.git", server.port);
    let marker = sb.marker("askpass");
    let askpass = sb.script(
        "askpass.sh",
        &format!("echo \"asked: $1\" >> {}\nexit 1", quoted(&marker)),
    );
    fs::write(
        sb.home.join(".gitconfig"),
        format!("[core]\n\taskPass = {}\n", askpass.display()),
    )
    .expect("write .gitconfig");

    // The product: the server answered, and no program was asked for a credential.
    let calls = sb.calls_on(process_path(), "ask001", Mode::Batch);
    let clone = run(&sb.runner(), &sb.clone_call(&calls, &address, None));
    show("C1 clone (a server that wants a credential)", &clone);
    assert_ne!(clone.output().code, Some(0));
    assert!(server.requests() > 0, "the server was never asked");
    assert!(!marker.exists(), "core.askPass ran in the product's call");

    // The control: the same call without the variables that stop a prompt and without the option
    // runs the program of the configuration, so that the answer above is not the server's.
    let without_the_variables = |rid: &str| {
        let calls = sb.calls_on(process_path(), rid, Mode::Batch);
        let mut call = sb.clone_call(&calls, &address, None);
        call.env.retain(|(name, _)| {
            name != OsStr::new("GIT_ASKPASS") && name != OsStr::new("SSH_ASKPASS")
        });
        call
    };
    let mut call = without_the_variables("ask002");
    drop_option(&mut call, "core.askPass=");
    let plain = run_by_hand(&sb, &call);
    eprintln!(
        "control (no variables, no option): {:?} {}",
        plain.status.code(),
        String::from_utf8_lossy(&plain.stderr).trim()
    );
    let asked = fs::read_to_string(&marker).expect("the control did not run core.askPass");
    assert!(asked.contains("Username for"), "{asked:?}");
    fs::remove_file(&marker).expect("remove the marker");

    // The option alone, without the variables, holds it too.
    let call = without_the_variables("ask003");
    let by_the_option = run_by_hand(&sb, &call);
    assert_ne!(by_the_option.status.code(), Some(0));
    assert!(!marker.exists(), "-c core.askPass= does not hold");
}

#[test]
fn control_characters_in_remote_lines_do_not_come_back() {
    let sb = Sandbox::new("remote");
    sb.commit(&[("README", "one\n")], "one");
    sb.publish();
    let (config, _) = sb.upload_hook(
        r#"printf 'one \033[31mred\033[0m two\r\033]0;evil title\007three \342\200\256bidi \033[2J\n' >&2
exec "$@""#,
    );
    sb.use_source(ADDRESS, &config);

    // The control: the bytes are in what git itself prints.
    let url = format!("file://{}", sb.src.display());
    let control = sb.root.join("control");
    let raw = sb.git_output(&sb.root, &["clone", &url, &control.display().to_string()]);
    assert!(
        raw.stderr.contains(&0x1b),
        "git printed no ESC: the case shows nothing"
    );
    assert!(raw.stderr.contains(&0x07));

    let calls = sb.calls(Mode::Batch);
    let clone = run(&sb.runner(), &sb.clone_call(&calls, ADDRESS, None));
    show("C1 clone (hostile remote lines)", &clone);
    let output = clone.success();
    let everything: Vec<&String> = clone
        .lines
        .iter()
        .chain(output.stderr_tail.iter())
        .collect();
    assert!(
        everything.iter().all(|line| is_clean(line)),
        "{everything:?}"
    );
    assert!(
        clone.lines.contains(&"remote: one red two".to_string()),
        "{:?}",
        clone.lines
    );
    assert!(
        clone.lines.contains(&"remote: three bidi".to_string()),
        "{:?}",
        clone.lines
    );
    assert!(
        output
            .stderr_tail
            .contains(&"remote: three bidi".to_string())
    );
}

// ---------------------------------------------------------------------------------------------
// Supervision with real git: timeout, cancel, TERM that is ignored, size
// ---------------------------------------------------------------------------------------------

/// A source whose upload side runs `body` (after it has recorded its group) in place of
/// `pack-objects`, and the call that clones it.
fn slow_clone(sb: &Sandbox, body: &str, timeout: Duration) -> (Calls, GitCall, PathBuf) {
    sb.commit(&[("README", "one\n")], "one");
    sb.publish();
    let (config, group_file) = sb.upload_hook(body);
    sb.use_source(ADDRESS, &config);
    let calls = sb.calls(Mode::Batch);
    let mut call = sb.clone_call(&calls, ADDRESS, None);
    call.timeout = timeout;
    (calls, call, group_file)
}

/// Runs `call` and cancels it as soon as the upload side has started. Returns the result, how
/// long the call took to return after the cancel, and the group that the hook recorded.
fn run_and_cancel_when_started(
    real: &RealGit,
    call: &GitCall,
    group_file: &Path,
) -> (Ran, Duration, Group) {
    let cancel = Cancel::new();
    let cancelled_at = Mutex::new(None);
    let ran = thread::scope(|scope| {
        scope.spawn(|| {
            let started = wait_for(group_file, Duration::from_secs(60));
            *cancelled_at.lock().unwrap() = Some(Instant::now());
            cancel.cancel();
            assert!(started.is_some(), "the sleeping upload-pack did not start");
        });
        run_call(real, call, &cancel)
    });
    let after_cancel = cancelled_at.lock().unwrap().expect("cancelled").elapsed();
    let group = Group::from_file(group_file, Duration::from_secs(1)).expect("group file");
    (ran, after_cancel, group)
}

#[test]
fn a_timeout_of_one_second_stops_a_clone_against_a_sleeping_upload_pack() {
    let sb = Sandbox::new("timeout");
    let (calls, call, group_file) =
        slow_clone(&sb, "sleep 30\nexec \"$@\"", Duration::from_secs(1));
    let real = sb.runner();
    // On a loaded machine the upload side may not be running yet after 1 s; then nothing of the
    // behaviour under test has been shown, and the case is run again (at most three times).
    for attempt in 1..=3 {
        let _ = fs::remove_file(&group_file);
        let _ = fs::remove_dir_all(calls.new_dir());
        let ran = run(&real, &call);
        show("C1 clone (1 s timeout)", &ran);
        eprintln!(
            "timeout (attempt {attempt}): returned after {:?}",
            ran.elapsed
        );
        assert!(
            matches!(ran.error(), GitError::TimedOut(limit) if *limit == Duration::from_secs(1)),
            "{:?}",
            ran.error()
        );
        assert_eq!(
            ran.error().to_string(),
            "git took longer than 1 second and was stopped"
        );
        assert!(ran.elapsed >= Duration::from_secs(1), "{:?}", ran.elapsed);
        assert!(ran.elapsed < Duration::from_secs(8), "{:?}", ran.elapsed);
        let Some(group) = Group::from_file(&group_file, Duration::from_millis(300)) else {
            eprintln!("timeout (attempt {attempt}): the upload side had not started; again");
            continue;
        };
        group.assert_gone("timeout");
        eprintln!("what git left of the clone: {}", calls.new_dir().exists());
        return;
    }
    panic!("the sleeping upload-pack did not start within 1 s in three runs");
}

#[test]
fn a_cancel_stops_a_clone_and_leaves_no_git_process() {
    let sb = Sandbox::new("cancel");
    let (_calls, call, group_file) =
        slow_clone(&sb, "sleep 30\nexec \"$@\"", Duration::from_secs(120));
    let (ran, after_cancel, group) = run_and_cancel_when_started(&sb.runner(), &call, &group_file);
    show("C1 clone (cancelled)", &ran);
    eprintln!("cancel: returned {after_cancel:?} after the cancel");
    assert!(
        matches!(ran.error(), GitError::Stopped),
        "{:?}",
        ran.error()
    );
    assert!(after_cancel < Duration::from_secs(5), "{after_cancel:?}");
    group.assert_gone("cancel");
}

#[test]
fn a_helper_that_ignores_term_is_killed_after_the_grace_and_nothing_is_left() {
    let sb = Sandbox::new("killed");
    // `trap '' TERM` is inherited by what the hook starts: only KILL can end them.
    let (calls, call, group_file) = slow_clone(
        &sb,
        "trap '' TERM\nsleep 30\nexec \"$@\"",
        Duration::from_secs(120),
    );
    let (ran, after_cancel, group) = run_and_cancel_when_started(&sb.runner(), &call, &group_file);
    show("C1 clone (helper ignores TERM)", &ran);
    eprintln!("kill: returned {after_cancel:?} after the cancel");
    assert!(
        matches!(ran.error(), GitError::Stopped),
        "{:?}",
        ran.error()
    );
    // TERM, then the grace, then KILL: the helper could not end sooner.
    let floor = limits::GIT_STOP_GRACE - Duration::from_millis(100);
    assert!(
        after_cancel >= floor,
        "{after_cancel:?} is before the grace of TERM ended"
    );
    assert!(
        after_cancel < limits::GIT_STOP_GRACE + Duration::from_secs(10),
        "{after_cancel:?}"
    );
    group.assert_gone("kill after the grace");
    // E17: git cannot clean up after a KILL; removing `.new-ITEMID-RID` is the action's (WP-175).
    eprintln!("what KILL left of the clone: {}", calls.new_dir().exists());
}

/// What an empty repository takes by the runner's rule (the larger of the length and the blocks
/// of every entry, directories too).
fn space_of_an_empty_repository(sb: &Sandbox) -> u64 {
    sb.git(&sb.root, &["init", "-q", "--template=", "skeleton"]);
    let mut total = 0;
    let mut dirs = vec![sb.root.join("skeleton")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("read dir").map(Result::unwrap) {
            let meta = entry.metadata().expect("metadata");
            total += meta.len().max(meta.blocks() * 512);
            if meta.is_dir() {
                dirs.push(entry.path());
            }
        }
    }
    total
}

#[test]
fn a_clone_that_grows_past_the_limit_is_stopped_while_it_runs() {
    let sb = Sandbox::new("growing");
    big_source(&sb);
    let skeleton = space_of_an_empty_repository(&sb);
    eprintln!("an empty repository takes {skeleton} bytes here, the limit is {GROWING_LIMIT}");
    assert!(
        skeleton * 2 <= GROWING_LIMIT,
        "an empty clone alone takes {skeleton} bytes on this volume: the limit would stop it before any data came"
    );
    let (config, group_file) =
        sb.upload_hook(&format!("\"$@\" | {{ head -c {GROWING_SENT}; sleep 30; }}"));
    sb.use_source(ADDRESS, &config);
    let calls = sb.calls(Mode::Batch);
    let mut call = sb.clone_call(&calls, ADDRESS, Some(GROWING_LIMIT));
    assert_eq!(
        call.size_watch.as_ref().map(|watch| watch.max_bytes),
        Some(GROWING_LIMIT)
    );
    call.timeout = Duration::from_secs(60);
    let ran = run(&sb.runner(), &call);
    let group = Group::from_file(&group_file, Duration::from_secs(1)).expect("group file");
    show("C1 clone (stalled, limit of 128 KiB)", &ran);
    eprintln!("size: returned after {:?}", ran.elapsed);
    assert!(
        matches!(ran.error(), GitError::TooBig(limit) if *limit == GROWING_LIMIT),
        "{:?}",
        ran.error()
    );
    assert!(ran.elapsed < Duration::from_secs(20), "{:?}", ran.elapsed);
    group.assert_gone("size limit");
}

#[test]
fn a_clone_that_ends_past_the_limit_is_too_big() {
    let sb = Sandbox::new("big");
    big_source(&sb);
    sb.use_source(ADDRESS, "");
    let calls = sb.calls(Mode::Batch);
    let ran = run(
        &sb.runner(),
        &sb.clone_call(&calls, ADDRESS, Some(SMALL_LIMIT)),
    );
    show("C1 clone (fast, limit of 4 KiB)", &ran);
    assert!(
        matches!(ran.error(), GitError::TooBig(limit) if *limit == SMALL_LIMIT),
        "{:?}",
        ran.error()
    );
    assert_eq!(
        ran.error().to_string(),
        "the clone passed 4 KiB and was stopped; use --depth 1, or --max-size 16K"
    );
    let ok = run(
        &sb.runner(),
        &sb.clone_call(
            &sb.calls_on(process_path(), "bbbbb2", Mode::Batch),
            ADDRESS,
            None,
        ),
    );
    ok.success();
}

/// The sum of the lengths of the files under `root`, and the sum of the bytes that the volume
/// gave them (blocks of 512 bytes); links are not followed.
fn tree_bytes(root: &Path) -> (u64, u64) {
    let (mut apparent, mut allocated) = (0, 0);
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("read dir").map(Result::unwrap) {
            let meta = entry.metadata().expect("metadata");
            if meta.is_dir() {
                dirs.push(entry.path());
            } else {
                apparent += meta.len();
                allocated += meta.blocks() * 512;
            }
        }
    }
    (apparent, allocated)
}

#[test]
fn a_clone_of_many_small_files_is_judged_by_the_space_it_takes_not_by_their_lengths() {
    let sb = Sandbox::new("small-files");
    let files: Vec<(String, String)> = (0..2000)
        .map(|n| (format!("d{}/f{n}.txt", n % 20), format!("file {n}\n")))
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    sb.commit(&files, "many small files");
    // One pack: the local `clone --bare` of thousands of loose objects failed on macOS ("failed to copy file").
    sb.git(&sb.work, &["repack", "-q", "-a", "-d"]);
    sb.publish();
    sb.use_source(ADDRESS, "");
    let limit = 1024 * 1024;

    // The control: the same clone without a limit works, and its lengths are far below the limit
    // while the space it takes is far above it, so that only the blocks can stop it.
    let calls = sb.calls_on(process_path(), "ssss01", Mode::Batch);
    let whole = run(&sb.runner(), &sb.clone_call(&calls, ADDRESS, None));
    whole.success();
    let (apparent, allocated) = tree_bytes(&calls.new_dir());
    eprintln!("small files: lengths {apparent} bytes, allocated {allocated} bytes, limit {limit}");
    assert!(
        apparent < limit / 2,
        "the lengths alone are near the limit: {apparent}"
    );
    assert!(
        allocated > 4 * limit,
        "this volume gives a small file no block of its own: the case shows nothing ({allocated})"
    );

    let calls = sb.calls_on(process_path(), "ssss02", Mode::Batch);
    let ran = run(&sb.runner(), &sb.clone_call(&calls, ADDRESS, Some(limit)));
    show("C1 clone (2000 small files, limit of 1 MiB)", &ran);
    assert!(
        matches!(ran.error(), GitError::TooBig(max) if *max == limit),
        "{:?}",
        ran.error()
    );
}

// ---------------------------------------------------------------------------------------------
// The caller's environment
// ---------------------------------------------------------------------------------------------

const ROLE: &str = "NOTED_TEST_ROLE";
const HOSTILE_TEST: &str = "a_hostile_variable_of_the_caller_does_not_reach_git";

fn role_dump() {
    // The `git` of this run is the script of the parent, first on `PATH`: it prints its
    // environment and its directory.
    let sb = Sandbox::make("env-dump", false);
    let calls = Calls::new(&sb.store, &item(), RID, Mode::Batch).expect("calls");
    let ran = run(&RealGit::new(), &calls.version());
    let printed = ran.stdout();
    let names: Vec<&str> = printed
        .lines()
        .filter_map(|line| line.split_once('=').map(|(name, _)| name))
        .collect();
    eprintln!("the child saw: {names:?}");
    for hostile in [
        "GIT_DIR",
        "GIT_SSH",
        "GIT_EXEC_PATH",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_KEY_0",
        "GIT_CONFIG_VALUE_0",
        "GIT_CONFIG_GLOBAL",
        "GIT_TEMPLATE_DIR",
        "GIT_EXTERNAL_DIFF",
        "GIT_ASKPASS_OVERRIDE",
        "DYLD_INSERT_LIBRARIES",
        "LD_PRELOAD",
        "GIT_TRACE",
    ] {
        assert!(!names.contains(&hostile), "{hostile} reached git");
    }
    assert!(
        printed.contains("GIT_ALLOW_PROTOCOL=http:https:ssh\n"),
        "{printed}"
    );
    assert!(printed.contains("GIT_TERMINAL_PROMPT=0\n"));
    assert!(printed.contains("GIT_CEILING_DIRECTORIES="));
    assert!(
        printed
            .lines()
            .any(|line| line.starts_with("GIT_SSH_COMMAND=ssh -o BatchMode=yes")),
        "the caller's GIT_SSH_COMMAND won: {printed}"
    );
    let cwd = printed.lines().last().expect("pwd");
    assert_eq!(Path::new(cwd), sb.store.join(".noted/repos"));
    println!("ROLE-OK dump");
}

fn role_real() {
    let sb = Sandbox::new("env-real");
    sb.commit(&[("README", "one\n")], "one");
    sb.publish();
    sb.use_source(ADDRESS, "");
    let calls = Calls::new(&sb.store, &item(), RID, Mode::Batch).expect("calls");
    let real = sb.runner();
    let clone = run(&real, &sb.clone_call(&calls, ADDRESS, None));
    show("C1 clone (hostile caller environment)", &clone);
    clone.success();
    let status = run(&real, &calls.status(Place::New).unwrap());
    status.success();
    assert!(
        !sb.marker("config-count").exists(),
        "GIT_CONFIG_COUNT reached git"
    );
    assert!(
        !sb.marker("template-env").exists(),
        "GIT_TEMPLATE_DIR reached git"
    );
    assert!(!calls.new_dir().join(".git/hooks/post-checkout").exists());
    println!("ROLE-OK real");
}

/// This process cannot set a variable (that needs `unsafe`), so the case starts the test binary
/// again with the hostile variables in the environment it gives it, and reads what it printed.
/// It shows that `Calls::new`, which reads the environment of the process, and `RealGit` pass
/// git nothing of them. It does not show what a variable would do to a git that the runner did
/// not start, and it does not run on a machine whose own configuration is hostile.
#[test]
fn a_hostile_variable_of_the_caller_does_not_reach_git() {
    match std::env::var(ROLE).as_deref() {
        Ok("dump") => return role_dump(),
        Ok("real") => return role_real(),
        _ => {}
    }
    let sb = Sandbox::new("env-parent");
    let by_count = sb.marker("config-count");
    let by_template = sb.marker("template-env");
    let count_script = sb.script(
        "count.sh",
        &format!("echo ran >> {}\nexit 1", quoted(&by_count)),
    );
    let template = sb.root.join("template-env");
    fs::create_dir_all(template.join("hooks")).expect("template dir");
    write_script(
        &template.join("hooks/post-checkout"),
        &format!("echo ran >> {}", quoted(&by_template)),
    );
    // The controls: plain git, given the same variables, runs both scripts.
    sb.commit(&[("README", "one\n")], "one");
    sb.publish();
    let control = sb.root.join("control");
    let output = sb
        .setup_command(&sb.root)
        .args(["clone", "-q"])
        .arg(format!("file://{}", sb.src.display()))
        .arg(&control)
        .env("GIT_TEMPLATE_DIR", &template)
        .output()
        .expect("start git");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = sb
        .setup_command(&control)
        .arg("status")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "core.fsmonitor")
        .env("GIT_CONFIG_VALUE_0", &count_script)
        .output()
        .expect("start git");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        by_template.exists(),
        "GIT_TEMPLATE_DIR is not hostile: the case shows nothing"
    );
    assert!(
        by_count.exists(),
        "GIT_CONFIG_COUNT is not hostile: the case shows nothing"
    );
    fs::remove_file(&by_template).expect("remove marker");
    fs::remove_file(&by_count).expect("remove marker");
    let fake = sb.root.join("fakebin");
    fs::create_dir_all(&fake).expect("fake dir");
    write_script(&fake.join("git"), "/usr/bin/env\npwd -P");
    let exe = std::env::current_exe().expect("test binary");
    for role in ["dump", "real"] {
        let mut path = OsString::new();
        if role == "dump" {
            path.push(fake.as_os_str());
            path.push(":");
        }
        path.push(process_path());
        let child = Command::new(&exe)
            .args(["--exact", HOSTILE_TEST, "--nocapture", "--test-threads=1"])
            .env(ROLE, role)
            .env("PATH", path)
            .env("HOME", &sb.home)
            .env("XDG_CONFIG_HOME", sb.home.join(".config"))
            .env("GIT_DIR", sb.root.join("no-such-dir.git"))
            .env("GIT_SSH", sb.root.join("no-such-ssh"))
            .env("GIT_EXEC_PATH", sb.root.join("no-such-exec-path"))
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "core.fsmonitor")
            .env("GIT_CONFIG_VALUE_0", &count_script)
            .env("GIT_CONFIG_GLOBAL", sb.root.join("no-such-config"))
            .env("GIT_TEMPLATE_DIR", &template)
            .env("GIT_EXTERNAL_DIFF", "/nonexistent")
            .env("GIT_TRACE", "1")
            .env("GIT_SSH_COMMAND", "evil-ssh")
            .env("GIT_ALLOW_PROTOCOL", "ext:file:http")
            // Not DYLD_INSERT_LIBRARIES: dyld would refuse to start this test binary itself.
            .env("LD_PRELOAD", "/nonexistent.so")
            .stdin(Stdio::null())
            .output()
            .expect("start the test binary");
        let out = String::from_utf8_lossy(&child.stdout);
        let err = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && out.contains(&format!("ROLE-OK {role}")),
            "role {role} failed:\n{out}\n{err}"
        );
        eprintln!("role {role}, the test binary started again with hostile variables:\n{err}");
    }
    assert!(!by_count.exists() && !by_template.exists());
}

// ---------------------------------------------------------------------------------------------
// The supervisor, with a `git` that misbehaves
// ---------------------------------------------------------------------------------------------

fn group_script(sb: &Sandbox, rest: &str) -> (String, PathBuf) {
    let group = sb.root.join("leader");
    (format!("echo $$ > {}\n{rest}", quoted(&group)), group)
}

fn leader_group(file: &Path) -> Group {
    Group::from_file(file, Duration::from_secs(1)).expect("the script wrote its group")
}

/// Prints the device and inode of the standard input of the script and of `/dev/null` (`stat`
/// of GNU first, then the one of BSD and macOS), and what `cat` reads from the standard input.
const STDIN_PROBE: &str = "id() { stat -L -c %d:%i \"$1\" 2>/dev/null || stat -L -f %d:%i \"$1\"; }
echo \"stdin-id $(id /dev/stdin)\"
echo \"null-id $(id /dev/null)\"
echo \"stdin-bytes $(cat | wc -c | tr -d ' ')\"";

/// Asserts that the probe saw `/dev/null` as standard input and read nothing from it.
fn assert_stdin_is_dev_null(printed: &str) {
    let find = |key: &str| {
        printed
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .map(str::to_string)
            .unwrap_or_else(|| panic!("no {key} line in {printed:?}"))
    };
    let (stdin_id, null_id) = (find("stdin-id "), find("null-id "));
    assert!(
        stdin_id.contains(':') && null_id.contains(':'),
        "stat gave no ids: {printed:?}"
    );
    assert_eq!(stdin_id, null_id, "the child's stdin is not /dev/null");
    assert_eq!(find("stdin-bytes "), "0", "the child read from stdin");
}

#[test]
fn the_child_leads_a_group_of_its_own_in_batch_mode_and_reads_nothing_from_stdin() {
    let sb = Sandbox::new("group");
    let call = sb.fake_call(
        &format!("echo \"pid $$\"\necho \"pgid $(ps -o pgid= -p $$ | tr -d ' ')\"\n{STDIN_PROBE}"),
        Mode::Batch,
    );
    let ran = run(&RealGit::new(), &call);
    let printed = ran.stdout();
    let pid = printed
        .lines()
        .find_map(|l| l.strip_prefix("pid "))
        .expect("pid");
    let pgid = printed
        .lines()
        .find_map(|l| l.strip_prefix("pgid "))
        .expect("pgid");
    assert_eq!(pid, pgid, "{printed}");
    assert_ne!(pgid, getpgrp().as_raw_nonzero().get().to_string());
    assert_stdin_is_dev_null(&printed);
}

const STDIN_TEST: &str = "the_child_gets_dev_null_as_stdin_whatever_the_test_process_has";

fn role_stdin() {
    let sb = Sandbox::make("stdin-role", false);
    let ran = run(&RealGit::new(), &sb.fake_call(STDIN_PROBE, Mode::Batch));
    assert_stdin_is_dev_null(&ran.stdout());
    println!("ROLE-OK stdin");
}

/// The test harness may give this process `/dev/null` as stdin, and then a child that inherited
/// it would look right. So the case starts the test binary again with a pipe that holds bytes as
/// its stdin: a runner that let the child inherit would show that pipe to the probe.
#[test]
fn the_child_gets_dev_null_as_stdin_whatever_the_test_process_has() {
    if std::env::var(ROLE).as_deref() == Ok("stdin") {
        return role_stdin();
    }
    let exe = std::env::current_exe().expect("test binary");
    let mut child = Command::new(&exe)
        .args(["--exact", STDIN_TEST, "--nocapture", "--test-threads=1"])
        .env(ROLE, "stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the test binary");
    let mut pipe = child.stdin.take().expect("stdin pipe");
    pipe.write_all(b"bytes that the git child must never read\n")
        .expect("write to the pipe");
    drop(pipe);
    let out = child.wait_with_output().expect("wait for the test binary");
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(
        out.status.success() && stdout.contains("ROLE-OK stdin"),
        "the role failed:\n{stdout}\n{stderr}"
    );
}

#[test]
fn a_call_that_is_not_one_of_the_eleven_starts_no_process() {
    let sb = Sandbox::new("audit");
    let ran_file = sb.marker("ran");
    let mut call = sb.fake_call(&format!("echo ran > {}", quoted(&ran_file)), Mode::Batch);
    let ok = run(&RealGit::new(), &call);
    ok.success();
    fs::remove_file(&ran_file).expect("the fake ran");

    call.args = vec![noted_git::GitArg::flag("push")];
    let pushed = run(&RealGit::new(), &call);
    assert!(
        matches!(pushed.error(), GitError::NotAllowed(_)),
        "{:?}",
        pushed.error()
    );
    let mut call = sb.fake_call(&format!("echo ran > {}", quoted(&ran_file)), Mode::Batch);
    call.env.push(("GIT_DIR".into(), "/elsewhere".into()));
    let polluted = run(&RealGit::new(), &call);
    assert!(
        matches!(polluted.error(), GitError::NotAllowed(_)),
        "{:?}",
        polluted.error()
    );
    call.env.pop();
    call.env
        .push(("GIT_ALLOW_PROTOCOL".into(), "http:https:ssh:file".into()));
    let widened = run(&sb.runner(), &call);
    assert!(
        matches!(widened.error(), GitError::NotAllowed(_)),
        "for_tests must not make a call with file in it pass the audit: {:?}",
        widened.error()
    );
    assert!(!ran_file.exists(), "a refused call started the fake git");
}

#[test]
fn a_missing_git_and_a_missing_directory_are_spawn_errors() {
    let sb = Sandbox::new("spawn");
    let empty = sb.root.join("empty");
    fs::create_dir_all(&empty).expect("empty dir");
    let calls = sb.calls_on(empty.into_os_string(), RID, Mode::Batch);
    let ran = run(&RealGit::new(), &calls.version());
    assert!(
        matches!(ran.error(), GitError::Spawn(text) if text == "git was not found on PATH"),
        "{:?}",
        ran.error()
    );
    let mut call = sb.fake_call("echo hi", Mode::Batch);
    call.dir = sb.root.join("no-such-dir");
    let ran = run(&RealGit::new(), &call);
    assert!(
        matches!(ran.error(), GitError::Spawn(text) if text.contains("does not exist")),
        "{:?}",
        ran.error()
    );
}

#[test]
fn an_escape_sequence_in_the_name_of_the_missing_directory_is_cleaned_out_of_the_spawn_error() {
    let sb = Sandbox::new("spawn-clean");
    // A store whose name holds a terminal title sequence and a bell; it is never created, so the
    // start fails and the sentence names the directory.
    let store = sb
        .root
        .join("store-\u{1b}]0;title\u{7}-end\u{1b}[31m!\u{1b}[0m");
    let calls = Calls::with_lookup(
        &store,
        &item(),
        RID,
        Mode::Batch,
        &sb.lookup(process_path()),
    )
    .expect("calls");
    let call = calls.version();
    assert!(
        call.dir.as_os_str().as_encoded_bytes().contains(&0x1b),
        "the case has no escape in the directory"
    );
    assert!(call.dir.ends_with(".noted/repos"));
    let ran = run(&RealGit::new(), &call);
    let GitError::Spawn(text) = ran.error() else {
        panic!("not a Spawn error: {:?}", ran.error());
    };
    eprintln!("Spawn text: {text}");
    assert!(
        text.ends_with("store--end!/.noted/repos does not exist"),
        "{text:?}"
    );
    assert!(
        !text.chars().any(char::is_control),
        "a control character is left: {text:?}"
    );
}

#[test]
fn the_two_streams_are_read_together_and_the_tail_of_stderr_is_kept_within_its_bound() {
    let sb = Sandbox::new("output");
    // 1 MB on standard error first: a reader that waited for standard output would wait for ever.
    // Standard output is within its bound (what passes it is the next case).
    let call = sb.fake_call(
        "yes err | head -c 1000000 >&2\nyes out | head -c 100000",
        Mode::Batch,
    );
    let ran = run(&RealGit::new(), &call);
    let output = ran.success();
    assert_eq!(output.stdout.len(), 100_000);
    assert!(output.stdout.starts_with(b"out\nout\n"));
    let tail_bytes: usize = output.stderr_tail.iter().map(String::len).sum();
    assert!(tail_bytes <= limits::GIT_MAX_OUTPUT_BYTES && tail_bytes > 200_000);
    assert!(output.stderr_tail.iter().all(|line| line == "err"));
    assert!(!ran.lines.is_empty() && ran.lines.iter().all(|line| line == "err"));
    assert!(ran.elapsed < Duration::from_secs(20), "{:?}", ran.elapsed);
}

#[test]
fn an_answer_on_stdout_of_exactly_the_limit_is_kept_whole_and_one_byte_more_is_an_error() {
    let sb = Sandbox::new("answer-limit");
    let limit = limits::GIT_MAX_OUTPUT_BYTES;
    let at_the_limit = run(
        &RealGit::new(),
        &sb.fake_call(&format!("yes out | head -c {limit}"), Mode::Batch),
    );
    let output = at_the_limit.success();
    assert_eq!(output.stdout.len(), limit);
    assert_eq!(output.stdout, "out\n".repeat(limit / 4).into_bytes());

    let past = run(
        &RealGit::new(),
        &sb.fake_call(&format!("yes out | head -c {}", limit + 1), Mode::Batch),
    );
    show("one byte past the limit", &past);
    assert!(
        matches!(past.error(), GitError::Io(_)),
        "{:?}",
        past.error()
    );
}

#[test]
fn an_answer_on_stdout_past_the_limit_is_an_error_and_nothing_of_it_comes_back() {
    let sb = Sandbox::new("answer-past");
    // 300 KiB, then a marker that a silent cut would have lost and a returned answer would show.
    let call = sb.fake_call(
        "yes out | head -c 307200\necho marker-after-the-cut\necho 'a line of stderr' >&2",
        Mode::Batch,
    );
    let ran = run(&RealGit::new(), &call);
    show("300 KiB on stdout", &ran);
    let GitError::Io(text) = ran.error() else {
        panic!("not an Io error: {:?}", ran.error());
    };
    assert_eq!(
        text,
        "the answer on standard output was longer than 256 KiB and was not used"
    );
    assert_eq!(
        ran.error().to_string(),
        "git could not be run: the answer on standard output was longer than 256 KiB and was not used"
    );
    assert!(!format!("{:?}", ran.error()).contains("marker"));
    // git was not stopped for it: the child ended by itself and its stderr was read to the end.
    assert_eq!(ran.lines, ["a line of stderr"]);
    assert!(ran.elapsed < Duration::from_secs(8), "{:?}", ran.elapsed);
}

#[test]
fn a_status_answer_past_the_limit_comes_back_cut_to_the_limit_and_every_other_call_is_an_error() {
    let sb = Sandbox::new("answer-c5");
    let limit = limits::GIT_MAX_OUTPUT_BYTES;
    // The headers of `status --porcelain=v2 --branch -z` first, then 300 KiB of entries, then a
    // marker that a returned answer must not hold.
    let header = "# branch.oid 0123456789abcdef0123456789abcdef01234567\0# branch.head main\0";
    let entry = "1 .M N... 100644 100644 100644 aaaa bbbb file\0";
    let body = r#"printf '# branch.oid 0123456789abcdef0123456789abcdef01234567\0# branch.head main\0'
yes '1 .M N... 100644 100644 100644 aaaa bbbb file' | tr '\n' '\0' | head -c 307200
echo marker-after-the-cut
echo 'a line of stderr' >&2"#;
    let calls = sb.calls_on(sb.fake_git(body), RID, Mode::Batch);
    let real = RealGit::new();

    let status = run(&real, &calls.status(Place::Clone).expect("status call"));
    show("C5 with 300 KiB on stdout", &status);
    let output = status.success();
    let mut first = header.as_bytes().to_vec();
    first.extend(entry.bytes().cycle().take(limit - header.len()));
    assert_eq!(output.stdout.len(), limit);
    assert_eq!(output.stdout, first, "not the first bytes of the answer");
    // git was not stopped for it: it ended by itself and its stderr was read to the end.
    assert_eq!(output.stderr_tail, ["a line of stderr"]);
    assert_eq!(status.lines, ["a line of stderr"]);
    assert!(
        status.elapsed < Duration::from_secs(8),
        "{:?}",
        status.elapsed
    );

    let id = "a".repeat(40);
    let at = Place::Clone;
    let others = [
        ("C0", calls.version()),
        ("C1", sb.clone_call(&calls, ADDRESS, None)),
        ("C2", calls.has_commit(at, "HEAD").expect("C2")),
        ("C3", calls.fetch_tip(at, TipSource::Head).expect("C3")),
        ("C3b", calls.fetch_commit(at, &id).expect("C3b")),
        ("C4", calls.switch(at, &id).expect("C4")),
        ("C6", calls.origin(at).expect("C6")),
        ("C7", calls.orphan(at).expect("C7")),
        ("C8", calls.ancestor(at, &id, "HEAD").expect("C8")),
        ("C9", calls.count(at, &id, "HEAD").expect("C9")),
        ("C10", calls.shallow(at).expect("C10")),
    ];
    for (name, call) in &others {
        let ran = run(&real, call);
        show(&format!("{name} with the same 300 KiB on stdout"), &ran);
        let GitError::Io(text) = ran.error() else {
            panic!("{name}: not an Io error: {:?}", ran.error());
        };
        assert_eq!(
            text, "the answer on standard output was longer than 256 KiB and was not used",
            "{name}"
        );
    }
}

#[test]
fn lines_end_at_newline_and_carriage_return_and_are_cleaned_and_a_last_line_without_one_comes() {
    let sb = Sandbox::new("lines");
    let call = sb.fake_call(
        r#"printf 'Receiving objects:  10%%\rReceiving objects:  20%%\rdone\n' >&2
printf '\033[31mred\033[0m \033]0;t\007x\n' >&2
printf '\n\n  \n' >&2
printf 'no newline at the end' >&2
printf 'out\n'"#,
        Mode::Batch,
    );
    let ran = run(&RealGit::new(), &call);
    let output = ran.success();
    let want = [
        "Receiving objects:  10%",
        "Receiving objects:  20%",
        "done",
        "red x",
        "no newline at the end",
    ];
    assert_eq!(ran.lines, want);
    assert_eq!(output.stderr_tail, want);
    assert_eq!(output.stdout, b"out\n");
}

#[test]
fn a_child_that_closes_its_pipes_and_stays_is_ended_by_the_timeout() {
    let sb = Sandbox::new("closed");
    let (script, group_file) = group_script(&sb, "exec >&- 2>&-\nsleep 30");
    let mut call = sb.fake_call(&script, Mode::Batch);
    call.timeout = SCRIPT_TIMEOUT;
    let ran = run(&RealGit::new(), &call);
    let group = leader_group(&group_file);
    assert!(
        matches!(ran.error(), GitError::TimedOut(_)),
        "{:?}",
        ran.error()
    );
    assert!(ran.elapsed >= SCRIPT_TIMEOUT && ran.elapsed < SCRIPT_TIMEOUT + Duration::from_secs(8));
    group.assert_gone("closed pipes");
}

#[test]
fn a_child_that_exits_while_a_member_holds_the_pipe_does_not_hold_the_call() {
    let sb = Sandbox::new("holder");
    let (script, group_file) = group_script(&sb, "sleep 30 &\necho started >&2\nexit 0");
    let call = sb.fake_call(&script, Mode::Batch);
    let ran = run(&RealGit::new(), &call);
    let group = leader_group(&group_file);
    show("a member holds the pipe", &ran);
    assert_eq!(ran.success().stderr_tail, ["started"]);
    assert!(ran.elapsed < Duration::from_secs(8), "{:?}", ran.elapsed);
    group.assert_gone("member holding the pipe");
}

#[test]
fn a_member_that_holds_the_pipe_and_ignores_term_is_killed_after_the_grace() {
    let sb = Sandbox::new("holder-term");
    let (script, group_file) = group_script(&sb, "trap '' TERM\nsleep 30 &\nexit 0");
    let call = sb.fake_call(&script, Mode::Batch);
    let ran = run(&RealGit::new(), &call);
    let group = leader_group(&group_file);
    show("a member that ignores TERM holds the pipe", &ran);
    ran.success();
    eprintln!("member ignoring TERM: returned after {:?}", ran.elapsed);
    assert!(
        ran.elapsed >= limits::GIT_STOP_GRACE - Duration::from_millis(100),
        "{:?}",
        ran.elapsed
    );
    assert!(ran.elapsed < Duration::from_secs(15), "{:?}", ran.elapsed);
    group.assert_gone("member ignoring TERM");
}

#[test]
fn a_stopped_child_is_continued_so_that_term_ends_it_before_the_grace() {
    let sb = Sandbox::new("stopped");
    // The child handles `TERM`, so a `TERM` that reaches a stopped child stays pending (it
    // runs the handler only when it runs again) and only `CONT` lets it end; a child with the
    // default action is ended by `TERM` alone on some systems, which would show nothing.
    let (script, group_file) = group_script(&sb, "trap 'exit 0' TERM\nkill -STOP $$\nsleep 30");
    let mut call = sb.fake_call(&script, Mode::Batch);
    call.timeout = SCRIPT_TIMEOUT;
    // A runner that took a stopped child for an exited one would wait for ever in `wait`.
    let ran = run_watched(&RealGit::new(), &call, &group_file, Duration::from_secs(30));
    let group = leader_group(&group_file);
    eprintln!("stopped child: returned after {:?}", ran.elapsed);
    assert!(matches!(ran.error(), GitError::TimedOut(_)));
    assert!(ran.elapsed >= SCRIPT_TIMEOUT, "{:?}", ran.elapsed);
    assert!(
        ran.elapsed < SCRIPT_TIMEOUT + limits::GIT_STOP_GRACE / 2,
        "the child was not continued, and ended only by KILL after the grace: {:?}",
        ran.elapsed
    );
    group.assert_gone("stopped child");
}

#[test]
fn a_member_in_a_group_of_its_own_is_not_reached_and_does_not_hold_the_call() {
    let sb = Sandbox::new("escapee");
    let escapee = sb.root.join("escapee");
    let (script, group_file) = group_script(
        &sb,
        &format!("set -m\nsleep 20 &\necho $! > {}\nexit 0", quoted(&escapee)),
    );
    let call = sb.fake_call(&script, Mode::Batch);
    let ran = run(&RealGit::new(), &call);
    let group = leader_group(&group_file);
    let pid = wait_for(&escapee, Duration::from_secs(2))
        .and_then(|text| text.trim().parse::<i32>().ok())
        .and_then(Pid::from_raw)
        .expect("the pid of the escapee");
    let alive = test_kill_process(pid).is_ok();
    // Clean up first, whatever the assertions say: this is the one process that the runner
    // cannot reach, and it is ours.
    let _ = kill_process(pid, Signal::KILL);
    ran.success();
    eprintln!(
        "member in a group of its own: the call returned after {:?}; the member was still alive: {alive}",
        ran.elapsed
    );
    assert!(ran.elapsed < Duration::from_secs(8), "{:?}", ran.elapsed);
    assert!(
        alive,
        "the member should have outlived the call: this limit is documented"
    );
    group.assert_gone("leader's group");
    let end = Instant::now() + Duration::from_secs(5);
    while test_kill_process(pid).is_ok() && Instant::now() < end {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        test_kill_process(pid).is_err(),
        "the escapee is still there"
    );
}

#[test]
fn a_slow_callback_does_not_delay_the_timeout_and_the_queue_is_dropped_on_stop() {
    let sb = Sandbox::new("slowcallback");
    let (script, group_file) = group_script(
        &sb,
        "i=0\nwhile [ $i -lt 20 ]; do echo \"line $i\" >&2; i=$((i+1)); done\nsleep 30",
    );
    let mut call = sb.fake_call(&script, Mode::Batch);
    call.timeout = SCRIPT_TIMEOUT;
    let mut seen = 0;
    let started = Instant::now();
    let result = RealGit::new().run(&call, &Cancel::new(), &mut |_| {
        seen += 1;
        thread::sleep(Duration::from_millis(500));
    });
    let elapsed = started.elapsed();
    let group = leader_group(&group_file);
    eprintln!("slow callback: {seen} of 20 lines delivered, returned after {elapsed:?}");
    assert!(matches!(result, Err(GitError::TimedOut(_))), "{result:?}");
    assert!(
        elapsed >= SCRIPT_TIMEOUT && elapsed < SCRIPT_TIMEOUT + Duration::from_secs(4),
        "{elapsed:?}"
    );
    assert!((1..20).contains(&seen), "{seen}");
    group.assert_gone("slow callback");
}

#[test]
fn a_panicking_callback_stops_the_child_before_the_panic_goes_on() {
    let sb = Sandbox::new("panicking");
    let (script, group_file) = group_script(&sb, "echo one >&2\nsleep 30");
    let mut call = sb.fake_call(&script, Mode::Batch);
    call.timeout = Duration::from_secs(20);
    let started = Instant::now();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        RealGit::new().run(&call, &Cancel::new(), &mut |_| {
            panic!("the callback failed")
        })
    }));
    let elapsed = started.elapsed();
    let group = leader_group(&group_file);
    let payload = outcome.expect_err("the panic of the callback goes on to the caller");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"the callback failed"));
    eprintln!("panicking callback: the panic arrived after {elapsed:?}");
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
    group.assert_gone("panicking callback");
}

#[test]
fn interactive_mode_has_no_timeout_no_pipes_and_stops_on_cancel() {
    let sb = Sandbox::new("interactive");
    let call = sb.fake_call("exit 7", Mode::Interactive);
    assert_eq!(call.timeout, Duration::ZERO);
    assert!(call.size_watch.is_none());
    let ran = run(&RealGit::new(), &call);
    let output = ran.output();
    assert_eq!(output.code, Some(7));
    assert!(output.stdout.is_empty() && output.stderr_tail.is_empty() && ran.lines.is_empty());

    // The child stays in the group of the caller: the terminal's own.
    let call = sb.fake_call(
        "ps -o pgid= -p $$ | tr -d ' ' > \"$0.pgid\"\nexit 0",
        Mode::Interactive,
    );
    run(&RealGit::new(), &call).success();
    let pgid = fs::read_to_string(sb.bin.join("git.pgid")).expect("pgid file");
    assert_eq!(pgid.trim(), getpgrp().as_raw_nonzero().get().to_string());

    // No timeout, and a cancel ends it (the child is the one process signalled).
    let pidfile = sb.root.join("pid");
    let call = sb.fake_call(
        &format!("echo $$ > {}\nexec sleep 30", quoted(&pidfile)),
        Mode::Interactive,
    );
    let cancel = Cancel::new();
    let ran = thread::scope(|scope| {
        scope.spawn(|| {
            let _ = wait_for(&pidfile, Duration::from_secs(30));
            thread::sleep(Duration::from_millis(300));
            cancel.cancel();
        });
        run_call(&RealGit::new(), &call, &cancel)
    });
    assert!(
        matches!(ran.error(), GitError::Stopped),
        "{:?}",
        ran.error()
    );
    assert!(ran.elapsed < Duration::from_secs(10), "{:?}", ran.elapsed);
    let pid = fs::read_to_string(&pidfile)
        .ok()
        .and_then(|text| text.trim().parse::<i32>().ok())
        .and_then(Pid::from_raw)
        .expect("pid");
    assert!(
        test_kill_process(pid).is_err(),
        "the interactive child is still there"
    );
}

// ---------------------------------------------------------------------------------------------
// The one test that needs the internet
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore = "needs the internet and the repository named by NOTED_TEST_REPO"]
fn network_clone() {
    let address = std::env::var("NOTED_TEST_REPO")
        .expect("NOTED_TEST_REPO names the https address of a repository to clone");
    let sb = Sandbox::new("network");
    let home = sb.home.clone().into_os_string();
    let calls = Calls::with_lookup(&sb.store, &item(), RID, Mode::Batch, &|name| match name {
        "HOME" => Some(home.clone()),
        "XDG_CONFIG_HOME" => None,
        other => std::env::var_os(other),
    })
    .expect("calls");
    let real = RealGit::new();
    let repo = Repository {
        address: &address,
        git_ref: None,
        pin: None,
    };
    let clone = run(
        &real,
        &calls.clone_new(&repo, Some(1), None).expect("clone call"),
    );
    show("network C1 clone", &clone);
    clone.success();
    let origin = run(&real, &calls.origin(Place::New).expect("origin call"));
    assert_eq!(origin.stdout(), format!("{address}\0"));
    run(&real, &calls.status(Place::New).expect("status call")).success();
}

// ---------------------------------------------------------------------------------------------
// ---- WP-175: the actions against a real git ----
//
// `inspect`, `clone_repository` and `update_repository` run by `RealGit` against repositories
// that these cases make in a temporary directory (the `Sandbox` above, a copy of the `store-v12`
// fixture for the noted store, no network, no `~/.gitconfig`). Every call of git that an action
// makes is printed with what it printed (`--nocapture`). Setup commands that a person would
// type in the clone (an edit, a commit, a stopped rebase) go through `Sandbox::git`.
//
// The cases that need `FakeGit` (the order of calls, every failing call, the checks of stored
// values, a stale write) are in `actions.rs`. The cases here show what only a real `git` shows.
// ---------------------------------------------------------------------------------------------

mod wp175 {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::time::SystemTime;

    use noted_core::ops::{self, NewRepository, PinChange};
    use noted_core::repository::{RepoInput, shell_quote};
    use noted_core::{Expect, Store};
    use noted_git::{
        CallKind as K, CloneFlags, CloneOptions, CloneOutcome, CloneState, GitFailure, Operation,
        Target, UpdateOptions, UpdateOutcome, clone_repository, inspect, update_repository,
    };

    const NOTE: &str = "01M8RQKRF80000000000000001";
    /// How long a case waits for a script of a child to start on a loaded machine.
    const START: Duration = Duration::from_secs(30);
    const SLEEPING_HOOK: &str = "sleep 30\nexec \"$@\"";

    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).expect("create dir");
        for entry in fs::read_dir(from).expect("read dir") {
            let entry = entry.expect("entry");
            let dest = to.join(entry.file_name());
            if entry.file_type().expect("file type").is_dir() {
                copy_tree(&entry.path(), &dest);
            } else {
                fs::copy(entry.path(), &dest).expect("copy file");
            }
        }
    }

    /// What `git` was asked, without the fixed `--git-dir`, `--work-tree` and `-c` hardening.
    fn shown(call: &GitCall) -> String {
        let args = call.args_lossy();
        let start = args
            .iter()
            .rposition(|arg| arg == "-c")
            .map_or(0, |at| at + 2);
        args[start.min(args.len())..].join(" ")
    }

    /// The runner of the product for tests, with a log of the calls that ran and what they
    /// printed, and an optional shorter timeout for the calls of one kind.
    struct Logged {
        real: RealGit,
        retime: Option<(K, Duration)>,
        ran: Mutex<Vec<K>>,
    }

    impl Logged {
        fn new(sb: &Sandbox) -> Logged {
            Logged {
                real: sb.runner(),
                retime: None,
                ran: Mutex::new(Vec::new()),
            }
        }

        fn with_timeout(sb: &Sandbox, kind: K, timeout: Duration) -> Logged {
            Logged {
                retime: Some((kind, timeout)),
                ..Logged::new(sb)
            }
        }

        fn kinds(&self) -> Vec<K> {
            self.ran.lock().expect("log").clone()
        }

        fn forget(&self) {
            self.ran.lock().expect("log").clear();
        }

        fn ran(&self, kind: K) -> bool {
            self.kinds().contains(&kind)
        }

        fn count(&self, kind: K) -> usize {
            self.kinds().iter().filter(|ran| **ran == kind).count()
        }
    }

    impl GitRunner for Logged {
        fn run(
            &self,
            call: &GitCall,
            cancel: &Cancel,
            line: &mut dyn FnMut(&str),
        ) -> Result<GitOutput, GitError> {
            let mut call = call.clone();
            if let Some((kind, timeout)) = self.retime
                && call.kind == kind
            {
                call.timeout = timeout;
            }
            let result = self.real.run(&call, cancel, line);
            match &result {
                Ok(output) => {
                    // An answer as long as the runner keeps would fill the log: its start shows it.
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let stdout: String = match stdout.char_indices().nth(1000) {
                        Some((at, _)) => {
                            format!("{}… ({} bytes in all)", &stdout[..at], output.stdout.len())
                        }
                        None => stdout.into_owned(),
                    };
                    eprintln!(
                        "  {:?}: git {}\n    -> code {:?}, stdout {stdout:?}, stderr tail {:?}",
                        call.kind,
                        shown(&call),
                        output.code,
                        output.stderr_tail
                    )
                }
                Err(error) => eprintln!(
                    "  {:?}: git {}\n    -> error {error:?}",
                    call.kind,
                    shown(&call)
                ),
            }
            self.ran.lock().expect("log").push(call.kind);
            result
        }
    }

    fn batch() -> CloneOptions {
        CloneOptions {
            depth: None,
            max_bytes: None,
            mode: Mode::Batch,
        }
    }

    /// A real noted store (a copy of `store-v12`) with one repository resource on the note, next
    /// to the sandbox that holds `HOME` and the source repository.
    struct Act {
        sb: Sandbox,
        store: Store,
        item: ItemId,
        rid: String,
    }

    impl Act {
        fn new(sb: Sandbox, typed: &str, pin: Option<&str>) -> Act {
            let root = sb.root.join("noted-store");
            copy_tree(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12"),
                &root,
            );
            let store = Store::open(&root).expect("open the store");
            let item: ItemId = NOTE.parse().expect("item id");
            let seen = ops::load_item(&store, &item).expect("load the item").1;
            let (rid, _) = ops::add_repository(
                &store,
                &item,
                NewRepository {
                    input: RepoInput::parse(typed).expect("the typed address"),
                    title: None,
                    note: None,
                },
                Expect::Hash(seen),
                "test",
            )
            .expect("add the repository");
            let act = Act {
                sb,
                store,
                item,
                rid,
            };
            if pin.is_some() {
                act.set_pin(pin);
            }
            act
        }

        fn set_pin(&self, pin: Option<&str>) {
            let r = self.resource();
            let change = PinChange {
                address: r.git.clone().expect("address"),
                git_ref: r.git_ref.clone(),
                pin: pin.map(str::to_owned),
            };
            let seen = ops::load_item(&self.store, &self.item).expect("load").1;
            ops::pin_repository(
                &self.store,
                &self.item,
                &self.rid,
                change,
                Expect::Hash(seen),
                "test",
            )
            .expect("write the pin");
        }

        fn resource(&self) -> noted_core::Resource {
            let (item, _) = ops::load_item(&self.store, &self.item).expect("load");
            item.resource(&self.rid).expect("the resource").clone()
        }

        fn pin(&self) -> Option<String> {
            self.resource().git_pin
        }

        /// What the front end hands over: the stored parts and the hash it saw.
        fn target(&self) -> Target {
            let r = self.resource();
            let hash = ops::load_item(&self.store, &self.item).expect("load").1;
            Target {
                item: self.item,
                rid: self.rid.clone(),
                address: r.git.expect("address"),
                git_ref: r.git_ref,
                pin: r.git_pin,
                hash,
            }
        }

        fn calls(&self) -> Calls {
            Calls::new(self.store.dir(), &self.item, &self.rid, Mode::Batch).expect("calls")
        }

        fn dir(&self) -> PathBuf {
            self.calls().clone_dir()
        }

        fn new_dir(&self) -> PathBuf {
            self.calls().new_dir()
        }

        fn item_rel(&self) -> String {
            format!("items/{}.md", self.item)
        }

        fn item_bytes(&self) -> Vec<u8> {
            fs::read(self.store.dir().join(self.item_rel())).expect("read the item")
        }

        /// The names in `.noted/repos`, the lock files apart.
        fn repos_names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.calls().repos_dir())
                .expect("read repos")
                .map(|entry| {
                    entry
                        .expect("entry")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .filter(|name| !name.starts_with(".lock-"))
                .collect();
            names.sort();
            names
        }

        /// Every file of the store outside `.noted`.
        fn store_files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
            fn walk(root: &Path, sub: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
                for entry in fs::read_dir(root.join(sub)).expect("read dir") {
                    let entry = entry.expect("entry");
                    let rel = sub.join(entry.file_name());
                    if rel == Path::new(".noted") {
                        continue;
                    }
                    if entry.file_type().expect("file type").is_dir() {
                        walk(root, &rel, out);
                    } else {
                        out.insert(rel, fs::read(entry.path()).expect("read file"));
                    }
                }
            }
            let mut out = BTreeMap::new();
            walk(self.store.dir(), Path::new(""), &mut out);
            out
        }

        fn changed_since(&self, before: &BTreeMap<PathBuf, Vec<u8>>) -> BTreeSet<String> {
            let after = self.store_files();
            before
                .keys()
                .chain(after.keys())
                .filter(|path| before.get(*path) != after.get(*path))
                .map(|path| path.display().to_string())
                .collect()
        }

        /// A `git` of the setup, run in the clone.
        fn git_in(&self, args: &[&str]) -> String {
            self.sb.git(&self.dir(), args)
        }

        fn try_git(&self, args: &[&str]) -> Output {
            self.sb.git_output(&self.dir(), args)
        }

        fn head(&self) -> String {
            self.git_in(&["rev-parse", "HEAD"])
        }

        /// The branch HEAD is on, `None` when it is detached.
        fn branch(&self) -> Option<String> {
            let output = self.try_git(&["symbolic-ref", "-q", "HEAD"]);
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
        }

        /// Every ref that holds HEAD, as C7 counts them and the others.
        fn holders(&self) -> String {
            self.git_in(&["for-each-ref", "--contains", "HEAD", "--format=%(refname)"])
        }

        /// Waits until the lock of this clone is free, for at most 5 s. An action that ended has
        /// closed its lock file, but another test of this binary may have started a child between
        /// the `fork` and the `exec` of which a copy of that descriptor still lives, and the lock
        /// belongs to the open file description, not to the descriptor. The product's own
        /// descriptor is close-on-exec, so such a copy ends with the child's `exec`. A lock that
        /// is still held after 5 s is a defect of the product and stops the test with a sentence.
        fn wait_until_the_lock_is_free(&self) {
            let path = self.calls().lock_path();
            let Ok(file) = fs::File::options().read(true).write(true).open(&path) else {
                return;
            };
            let began = Instant::now();
            loop {
                match flock(&file, FlockOperation::NonBlockingLockExclusive) {
                    Ok(()) => break,
                    Err(Errno::WOULDBLOCK) if began.elapsed() < Duration::from_secs(5) => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("the lock {path:?} was still held after 5 s: {error:?}"),
                }
            }
            if began.elapsed() >= Duration::from_millis(5) {
                eprintln!(
                    "the lock was held {:?} after the last action",
                    began.elapsed()
                );
            }
        }

        fn clone_with(
            &self,
            runner: &dyn GitRunner,
            opts: CloneOptions,
            cancel: &Cancel,
        ) -> Result<CloneOutcome, GitFailure> {
            self.wait_until_the_lock_is_free();
            eprintln!("noted repo clone (pin {:?}):", self.pin());
            let result = clone_repository(
                runner,
                &self.store,
                &self.target(),
                opts,
                cancel,
                &mut |_| {},
            );
            eprintln!("  => {result:?}");
            result
        }

        fn clone(&self, runner: &Logged) -> Result<CloneOutcome, GitFailure> {
            self.clone_with(runner, batch(), &Cancel::new())
        }

        fn update_with(
            &self,
            runner: &dyn GitRunner,
            to: Option<&str>,
            cancel: &Cancel,
        ) -> Result<UpdateOutcome, GitFailure> {
            self.wait_until_the_lock_is_free();
            eprintln!("noted repo update (pin {:?}, --to {to:?}):", self.pin());
            let opts = UpdateOptions {
                to: to.map(str::to_owned),
                mode: Mode::Batch,
            };
            let result = update_repository(
                runner,
                &self.store,
                &self.target(),
                opts,
                cancel,
                &mut |_| {},
            );
            eprintln!("  => {result:?}");
            result
        }

        fn update(&self, runner: &Logged, to: Option<&str>) -> Result<UpdateOutcome, GitFailure> {
            self.update_with(runner, to, &Cancel::new())
        }

        fn state_of(&self, runner: &Logged, t: &Target) -> CloneState {
            eprintln!("noted repo status:");
            let state = inspect(runner, self.store.dir(), t, &Cancel::new()).expect("inspect");
            eprintln!("  => {state:?}");
            state
        }

        fn state(&self, runner: &Logged) -> CloneState {
            self.state_of(runner, &self.target())
        }
    }

    fn flags_of(state: &CloneState) -> CloneFlags {
        match state {
            CloneState::NoPin { flags }
            | CloneState::AtPin { flags, .. }
            | CloneState::Behind { flags, .. }
            | CloneState::Ahead { flags, .. }
            | CloneState::Diverged { flags, .. }
            | CloneState::PinMissing { flags, .. } => *flags,
            other => panic!("a state without flags: {other:?}"),
        }
    }

    /// A source with three commits behind `ADDRESS`: the first has `README`, the second changes
    /// it and adds `two.txt`, the third adds `three.txt`.
    fn source3(name: &str) -> (Sandbox, [String; 3]) {
        let sb = Sandbox::new(name);
        let c1 = sb.commit(&[("README", "one\n")], "one");
        let c2 = sb.commit(&[("README", "two\n"), ("two.txt", "two\n")], "two");
        let c3 = sb.commit(&[("three.txt", "three\n")], "three");
        sb.publish();
        sb.use_source(ADDRESS, "");
        (sb, [c1, c2, c3])
    }

    /// A new commit with these files on the branch of the work clone, published to the source.
    fn advance_files(sb: &Sandbox, files: &[(&str, &str)]) -> String {
        let id = sb.commit(files, "next");
        sb.publish();
        id
    }

    fn advance(sb: &Sandbox, file: &str) -> String {
        advance_files(sb, &[(file, &format!("{file}\n"))])
    }

    /// A commit that no branch of the source holds: only `refs/pull/1/head` of the source does,
    /// which `git clone` does not fetch and a request for its id does.
    fn hidden_commit(sb: &Sandbox) -> String {
        sb.git(&sb.work, &["switch", "-q", "-c", "hidden"]);
        let id = sb.commit(&[("hidden.txt", "hidden\n")], "hidden");
        sb.git(&sb.work, &["switch", "-q", "main"]);
        sb.publish();
        sb.git(&sb.src, &["update-ref", "refs/pull/1/head", &id]);
        sb.git(&sb.src, &["update-ref", "-d", "refs/heads/hidden"]);
        id
    }

    /// A commit that a person makes in the clone.
    fn user_commit(act: &Act, file: &str) -> String {
        fs::write(act.dir().join(file), format!("{file}\n")).expect("write file");
        act.git_in(&["add", file]);
        act.git_in(&["commit", "-q", "-m", file]);
        act.head()
    }

    fn only_item_changed(act: &Act, before: &BTreeMap<PathBuf, Vec<u8>>) {
        assert_eq!(
            act.changed_since(before),
            BTreeSet::from([act.item_rel()]),
            "the one write changes the item and nothing else outside .noted"
        );
    }

    // -----------------------------------------------------------------------------------------
    // clone
    // -----------------------------------------------------------------------------------------

    #[test]
    fn a_new_clone_pins_the_head_it_cloned_and_a_second_clone_changes_nothing() {
        eprintln!("tested with {}", require_git());
        let (sb, [_c1, _c2, c3]) = source3("clone-new");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        let before = act.store_files();

        let out = act.clone(&runner).expect("clone");
        assert_eq!(
            out,
            CloneOutcome::Cloned {
                commit: c3.clone(),
                pinned: true
            }
        );
        assert_eq!(act.pin(), Some(c3.clone()));
        only_item_changed(&act, &before);
        assert_eq!(act.head(), c3);
        assert_eq!(act.branch().as_deref(), Some("refs/heads/main"));
        assert!(!act.new_dir().exists());
        assert_eq!(
            act.repos_names(),
            vec![format!("{}-{}", act.item, act.rid)],
            "one directory in .noted/repos: the clone"
        );
        assert_eq!(
            runner.kinds(),
            [K::Version, K::Clone, K::HasCommit],
            "C0, C1, C2 on HEAD; the write is no call of git"
        );

        // R5: a clone that exists never writes the pin.
        let before = act.store_files();
        runner.forget();
        assert_eq!(
            act.clone(&runner).expect("second clone"),
            CloneOutcome::AlreadyAtPin
        );
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert!(!runner.ran(K::Clone) && !runner.ran(K::Switch));
    }

    #[test]
    fn a_new_clone_lands_on_an_older_pin_and_the_item_is_not_written() {
        let (sb, [c1, _c2, _c3]) = source3("clone-pin");
        let act = Act::new(sb, ADDRESS, Some(&c1));
        let runner = Logged::new(&act.sb);
        let before = act.store_files();

        let out = act.clone(&runner).expect("clone");
        assert_eq!(
            out,
            CloneOutcome::Cloned {
                commit: c1.clone(),
                pinned: false
            }
        );
        assert_eq!(act.head(), c1);
        assert_eq!(act.branch(), None, "HEAD is detached at the pin");
        assert!(!act.dir().join("two.txt").exists());
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.pin(), Some(c1));
        assert!(!act.new_dir().exists());
    }

    #[test]
    fn an_existing_clone_moves_to_the_pin_only_when_nothing_is_lost() {
        let (sb, [c1, _c2, c3]) = source3("clone-existing");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        assert_eq!(act.head(), c3);

        // Another device pinned an older commit: this clone is ahead of it, and `main` holds c3.
        act.set_pin(Some(&c1));
        let before = act.store_files();
        assert!(matches!(
            act.state(&runner),
            CloneState::Ahead { by: 2, .. }
        ));
        let out = act.clone(&runner).expect("move back");
        assert_eq!(out, CloneOutcome::Moved { commit: c1.clone() });
        assert_eq!(act.head(), c1);
        assert_eq!(act.branch(), None);
        assert_eq!(act.git_in(&["rev-parse", "main"]), c3, "main keeps c3");
        assert!(!act.dir().join("three.txt").exists());
        assert_eq!(act.changed_since(&before), BTreeSet::new());

        // And forward again: behind the pin by two.
        act.set_pin(Some(&c3));
        assert!(matches!(
            act.state(&runner),
            CloneState::Behind { by: 2, .. }
        ));
        let out = act.clone(&runner).expect("move forward");
        assert_eq!(out, CloneOutcome::Moved { commit: c3.clone() });
        assert_eq!(act.head(), c3);
        assert!(act.dir().join("three.txt").is_file());

        // A commit on `main` that the pin does not have: moving to the pin loses nothing.
        act.git_in(&["switch", "-q", "main"]);
        let local = user_commit(&act, "local.txt");
        assert_eq!(act.git_in(&["rev-parse", "main"]), local);
        assert!(matches!(
            act.state(&runner),
            CloneState::Ahead { by: 1, .. }
        ));
        let out = act.clone(&runner).expect("clone with a local commit");
        assert_eq!(out, CloneOutcome::Moved { commit: c3.clone() });
        assert_eq!(act.git_in(&["rev-parse", "main"]), local, "main keeps it");
        assert_eq!(act.head(), c3);
    }

    #[test]
    fn a_shallow_clone_is_flagged_and_stays_a_clone() {
        let (sb, [_c1, _c2, c3]) = source3("shallow");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        let opts = CloneOptions {
            depth: Some(1),
            ..batch()
        };
        let out = act
            .clone_with(&runner, opts, &Cancel::new())
            .expect("shallow clone");
        assert_eq!(
            out,
            CloneOutcome::Cloned {
                commit: c3,
                pinned: true
            }
        );
        let state = act.state(&runner);
        assert!(flags_of(&state).shallow, "{state:?}");
        assert_eq!(act.git_in(&["rev-list", "--count", "HEAD"]), "1");
    }

    // -----------------------------------------------------------------------------------------
    // inspect
    // -----------------------------------------------------------------------------------------

    #[test]
    fn inspect_reads_every_state_of_a_real_clone_and_runs_no_fetch() {
        let (sb, [c1, c2, c3]) = source3("inspect");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);

        // No directory: no clone, and no git run at all.
        let t = act.target();
        assert_eq!(act.state_of(&runner, &t), CloneState::NoClone);
        assert!(runner.kinds().is_empty(), "{:?}", runner.kinds());

        // A directory that is no repository.
        fs::create_dir_all(act.dir()).expect("dir");
        fs::write(act.dir().join("mine.txt"), "mine\n").expect("file");
        assert_eq!(act.state_of(&runner, &t), CloneState::Broken);
        assert!(runner.kinds().is_empty(), "{:?}", runner.kinds());
        fs::remove_dir_all(act.dir()).expect("remove");

        act.clone(&runner).expect("clone");
        runner.forget();
        let with = |pin: Option<&str>| Target {
            pin: pin.map(str::to_owned),
            ..act.target()
        };

        assert!(matches!(
            act.state_of(&runner, &with(None)),
            CloneState::NoPin { .. }
        ));
        match act.state_of(&runner, &with(Some(&c3))) {
            CloneState::AtPin {
                commit,
                branch,
                flags,
            } => {
                assert_eq!(commit, c3);
                assert_eq!(branch.as_deref(), Some("main"));
                assert_eq!(flags, CloneFlags::default());
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            act.state_of(&runner, &with(Some(&c2))),
            CloneState::Ahead { by: 1, .. }
        ));
        let missing = "0123456789abcdef0123456789abcdef01234567";
        match act.state_of(&runner, &with(Some(missing))) {
            CloneState::PinMissing { pin, .. } => assert_eq!(pin, missing),
            other => panic!("{other:?}"),
        }

        act.git_in(&["switch", "-q", "--detach", &c1]);
        assert!(matches!(
            act.state_of(&runner, &with(Some(&c3))),
            CloneState::Behind { by: 2, .. }
        ));
        let local = user_commit(&act, "local.txt");
        match act.state_of(&runner, &with(Some(&c3))) {
            CloneState::Diverged { head, pin, flags } => {
                assert_eq!((head, pin), (local, c3.clone()));
                assert!(flags.head_on_no_ref && !flags.tracked_changes);
            }
            other => panic!("{other:?}"),
        }

        // `inspect` is local: none of these runs a clone or a fetch.
        for network in [K::Clone, K::FetchTip, K::FetchCommit, K::Switch] {
            assert!(!runner.ran(network), "{network:?} ran");
        }
        assert!(!runner.ran(K::Version), "inspect does not run C0");
    }

    #[test]
    fn a_clone_whose_origin_is_not_the_address_is_elsewhere_and_nothing_moves() {
        let (sb, [..]) = source3("elsewhere");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        let other = "https://example.invalid/other/repo.git";
        act.git_in(&["remote", "set-url", "origin", other]);
        let c4 = advance(&act.sb, "four.txt");
        let (head, item) = (act.head(), act.item_bytes());
        runner.forget();

        match act.state(&runner) {
            CloneState::Elsewhere { origin, expected } => {
                assert_eq!((origin.as_str(), expected.as_str()), (other, ADDRESS));
            }
            other => panic!("{other:?}"),
        }
        let dir = shell_quote(&act.dir().display().to_string());
        for failure in [
            act.update(&runner, None).expect_err("update stops"),
            act.clone(&runner).expect_err("clone stops"),
        ] {
            let GitFailure::NotAllowed(text) = &failure else {
                panic!("{failure:?}");
            };
            assert!(
                text.contains(&format!(
                    "move the directory {dir} away and run noted repo clone"
                )),
                "{text}"
            );
            assert!(
                text.contains(&format!(
                    "git -C {dir} remote set-url origin {}",
                    shell_quote(ADDRESS)
                )),
                "{text}"
            );
        }
        for stopped_before in [K::FetchTip, K::FetchCommit, K::Switch, K::Clone] {
            assert!(!runner.ran(stopped_before), "{stopped_before:?} ran");
        }
        assert_eq!((act.head(), act.item_bytes()), (head, item));
        assert_ne!(act.pin(), Some(c4));
    }

    /// A second address that nothing may fetch from: a name under `.invalid`, which `insteadOf`
    /// of the temporary `HOME` sends to a local repository with a history of its own, so that
    /// even a fetch that should not run could not leave the machine.
    const OTHER: &str = "https://example.invalid/other/repo.git";

    fn another_source(sb: &Sandbox) -> String {
        let work = sb.root.join("other-work");
        let bare = sb.root.join("other.git");
        fs::create_dir_all(&work).expect("create dir");
        sb.git(&work, &["init", "-q", "--initial-branch=main"]);
        fs::write(work.join("other.txt"), "other\n").expect("write");
        sb.git(&work, &["add", "-A"]);
        sb.git(&work, &["commit", "-q", "-m", "other"]);
        let tip = sb.git(&work, &["rev-parse", "HEAD"]);
        sb.git(
            &sb.root,
            &[
                "clone",
                "-q",
                "--bare",
                &work.display().to_string(),
                &bare.display().to_string(),
            ],
        );
        sb.use_source(
            ADDRESS,
            &format!(
                "[url \"file://{}\"]\n\tinsteadOf = {OTHER}\n",
                bare.display()
            ),
        );
        tip
    }

    /// A clone at `c2` (detached) whose pin is `c3`, so that `clone` would move it, of a source
    /// whose tip is a fourth commit, so that `update` would pin and fetch it; and a second
    /// repository (`another_source`) that is not the address.
    fn behind_its_pin(name: &str) -> (Act, [String; 3]) {
        let (sb, [_c1, c2, c3]) = source3(name);
        let other_tip = another_source(&sb);
        let act = Act::new(sb, ADDRESS, Some(&c2));
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone at the older pin");
        act.set_pin(Some(&c3));
        let c4 = advance(&act.sb, "four.txt");
        assert_ne!(c4, other_tip);
        assert_eq!(act.head(), c2);
        (act, [c2, c3, other_tip])
    }

    /// Every ref of the clone with its id, `refs/noted/tip` and `refs/remotes` among them.
    fn all_refs(act: &Act) -> String {
        act.git_in(&["for-each-ref", "--format=%(refname) %(objectname)"])
    }

    /// `inspect` says `Elsewhere` with the two values in `shown`, and `update` and `clone` stop
    /// after C0 and C6: no fetch, no switch, no clone, no write, no `.new-` directory.
    fn two_values_are_elsewhere_and_nothing_moves(
        act: &Act,
        [c2, c3, _]: &[String; 3],
        case: &str,
        shown: [&str; 2],
    ) {
        let urls = act.git_in(&[
            "config",
            "--local",
            "--includes",
            "--get-all",
            "remote.origin.url",
        ]);
        assert_eq!(
            urls,
            format!("{}\n{}", shown[0], shown[1]),
            "{case}: the setup"
        );

        let runner = Logged::new(&act.sb);
        let (head, branch, refs, item) =
            (act.head(), act.branch(), all_refs(act), act.item_bytes());
        let (repos, pin) = (act.repos_names(), act.pin());
        assert_eq!(
            (head.as_str(), pin.as_deref()),
            (c2.as_str(), Some(c3.as_str()))
        );

        match act.state(&runner) {
            CloneState::Elsewhere { origin, expected } => {
                assert_eq!(
                    origin,
                    format!("more than one address (2): {}, {}", shown[0], shown[1]),
                    "{case}"
                );
                assert_eq!(expected, ADDRESS);
            }
            other => panic!("{case}: {other:?}"),
        }
        assert_eq!(
            runner.kinds(),
            [K::Origin],
            "{case}: inspect stops after C6"
        );

        runner.forget();
        for (name, failure) in [
            (
                "update",
                act.update(&runner, None).expect_err("update stops"),
            ),
            ("clone", act.clone(&runner).expect_err("clone stops")),
        ] {
            let GitFailure::NotAllowed(text) = &failure else {
                panic!("{case} {name}: {failure:?}");
            };
            assert!(
                text.contains("more than one address (2)"),
                "{case} {name}: {text}"
            );
            assert!(text.contains("noted repo clone"), "{case} {name}: {text}");
            assert!(!text.contains("set-url"), "{case} {name}: {text}");
        }
        assert_eq!(
            runner.kinds(),
            [K::Version, K::Origin, K::Version, K::Origin],
            "{case}: C0 and C6 of each action, no C3, no C3b, no C4, no clone"
        );
        assert_eq!(act.head(), head, "{case}");
        assert_eq!(act.branch(), branch, "{case}");
        assert_eq!(
            all_refs(act),
            refs,
            "{case}: refs/noted/tip, refs/remotes and the rest"
        );
        assert_eq!(act.item_bytes(), item, "{case}: no pin is written");
        assert_eq!(act.pin(), pin, "{case}");
        assert_eq!(act.repos_names(), repos, "{case}: no .new- directory");
    }

    #[test]
    fn a_clone_with_two_values_of_the_origin_is_elsewhere_in_either_order_and_nothing_moves() {
        // The address is not the first: `git fetch origin` would use the other one.
        let (act, found) = behind_its_pin("two-values-other-first");
        act.git_in(&["config", "--local", "--unset-all", "remote.origin.url"]);
        act.git_in(&["config", "--local", "--add", "remote.origin.url", OTHER]);
        act.git_in(&["config", "--local", "--add", "remote.origin.url", ADDRESS]);
        two_values_are_elsewhere_and_nothing_moves(
            &act,
            &found,
            "other, address",
            [OTHER, ADDRESS],
        );

        // The address is the first: `git config --get` would say it, and so would a reader that
        // takes the first value.
        let (act, found) = behind_its_pin("two-values-address-first");
        act.git_in(&["config", "--local", "--add", "remote.origin.url", OTHER]);
        two_values_are_elsewhere_and_nothing_moves(
            &act,
            &found,
            "address, other",
            [ADDRESS, OTHER],
        );

        // The same value twice is two values (h13).
        let (act, found) = behind_its_pin("two-values-the-same");
        act.git_in(&["config", "--local", "--add", "remote.origin.url", ADDRESS]);
        two_values_are_elsewhere_and_nothing_moves(
            &act,
            &found,
            "address twice",
            [ADDRESS, ADDRESS],
        );
    }

    #[test]
    fn a_second_value_in_an_included_file_is_elsewhere_before_and_after_the_url_line() {
        let include = |act: &Act, value: &str| {
            fs::write(
                act.dir().join(".git/inc.cfg"),
                format!("[remote \"origin\"]\n\turl = {value}\n"),
            )
            .expect("write the included file");
        };

        // The include comes after the `url` line of `.git/config`: its value is the second.
        let (act, found) = behind_its_pin("include-after");
        include(&act, OTHER);
        act.git_in(&["config", "--local", "include.path", "inc.cfg"]);
        let config = fs::read_to_string(act.dir().join(".git/config")).expect("config");
        assert!(config.find("url = ").expect("url") < config.find("[include]").expect("include"));
        two_values_are_elsewhere_and_nothing_moves(&act, &found, "include after", [ADDRESS, OTHER]);

        // The include comes before it: its value is the first, as `git fetch origin` reads it.
        let (act, found) = behind_its_pin("include-before");
        include(&act, OTHER);
        let path = act.dir().join(".git/config");
        let config = fs::read_to_string(&path).expect("config");
        fs::write(&path, format!("[include]\n\tpath = inc.cfg\n{config}")).expect("write config");
        two_values_are_elsewhere_and_nothing_moves(
            &act,
            &found,
            "include before",
            [OTHER, ADDRESS],
        );

        // An included file that holds the address again makes it twice.
        let (act, found) = behind_its_pin("include-the-same");
        include(&act, ADDRESS);
        act.git_in(&["config", "--local", "include.path", "inc.cfg"]);
        two_values_are_elsewhere_and_nothing_moves(
            &act,
            &found,
            "include, same",
            [ADDRESS, ADDRESS],
        );
    }

    #[test]
    fn an_include_of_a_file_that_is_missing_changes_nothing_and_update_works() {
        // The control: git ignores a missing included file, C6 prints the one value, and both
        // actions run as they do without the include (c07).
        let (act, [c2, c3, _]) = behind_its_pin("include-missing");
        act.git_in(&["config", "--local", "include.path", "missing.cfg"]);
        assert!(!act.dir().join(".git/missing.cfg").exists());
        let urls = act.git_in(&[
            "config",
            "--local",
            "--includes",
            "--get-all",
            "remote.origin.url",
        ]);
        assert_eq!(urls, ADDRESS);

        let runner = Logged::new(&act.sb);
        match act.state(&runner) {
            CloneState::Behind { by: 1, .. } => {}
            other => panic!("{other:?}"),
        }
        // `clone` moves to the pin and writes nothing; then `update` fetches and pins the tip.
        let before = act.store_files();
        assert_eq!(
            act.clone(&runner).expect("clone"),
            CloneOutcome::Moved { commit: c3.clone() }
        );
        assert_eq!(act.head(), c3);
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        let out = act.update(&runner, None).expect("update");
        let UpdateOutcome::Pinned { commit, moved } = out else {
            panic!("{out:?}");
        };
        assert!(moved && commit != c3 && commit != c2);
        assert_eq!(act.pin(), Some(commit.clone()));
        assert_eq!(act.head(), commit);
        only_item_changed(&act, &before);
        assert_eq!(runner.count(K::FetchTip), 1);
    }

    // -----------------------------------------------------------------------------------------
    // update
    // -----------------------------------------------------------------------------------------

    #[test]
    fn update_pins_the_new_tip_and_moves_the_clone_beside_untouched_remote_tracking_refs() {
        let (sb, [_c1, _c2, c3]) = source3("update-move");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        let remotes = act.git_in(&["for-each-ref", "refs/remotes"]);
        assert!(remotes.contains(&c3), "{remotes}");
        let c4 = advance(&act.sb, "four.txt");
        let before = act.store_files();
        runner.forget();

        let out = act.update(&runner, None).expect("update");
        assert_eq!(
            out,
            UpdateOutcome::Pinned {
                commit: c4.clone(),
                moved: true
            }
        );
        assert_eq!(act.pin(), Some(c4.clone()));
        only_item_changed(&act, &before);
        assert_eq!(act.head(), c4);
        assert!(act.dir().join("four.txt").is_file());
        assert_eq!(act.git_in(&["rev-parse", "refs/noted/tip"]), c4);
        assert_eq!(
            act.git_in(&["for-each-ref", "refs/remotes"]),
            remotes,
            "update fetches into refs/noted/tip and leaves refs/remotes as they were"
        );
        assert_eq!(runner.count(K::FetchTip), 1);
        assert!(!runner.ran(K::Clone));

        // The same tip again: nothing is written, nothing moves.
        let before = act.store_files();
        assert_eq!(
            act.update(&runner, None).expect("again"),
            UpdateOutcome::AlreadyTip
        );
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.head(), c4);
    }

    #[test]
    fn an_annotated_tag_is_pinned_as_the_commit_it_names_and_followed_when_it_moves() {
        let (sb, [c1, _c2, c3]) = source3("tag");
        sb.git(&sb.work, &["tag", "-a", "v1", "-m", "first release", &c1]);
        sb.publish();
        let tag_object = sb.git(&sb.work, &["rev-parse", "v1"]);
        assert_ne!(tag_object, c1, "an annotated tag is an object of its own");
        let act = Act::new(sb, &format!("{ADDRESS}#v1"), None);
        let runner = Logged::new(&act.sb);

        let out = act.clone(&runner).expect("clone");
        assert_eq!(
            out,
            CloneOutcome::Cloned {
                commit: c1.clone(),
                pinned: true
            }
        );
        assert_eq!(
            act.pin(),
            Some(c1.clone()),
            "the commit, not the tag object"
        );
        assert_eq!(act.head(), c1);

        act.sb.git(
            &act.sb.work,
            &["tag", "-f", "-a", "v1", "-m", "second release", &c3],
        );
        act.sb.publish();
        runner.forget();
        let out = act.update(&runner, None).expect("update");
        assert_eq!(
            out,
            UpdateOutcome::Pinned {
                commit: c3.clone(),
                moved: true
            }
        );
        assert_eq!(act.pin(), Some(c3.clone()));
        assert_eq!(act.git_in(&["cat-file", "-t", &c3]), "commit");
        assert_eq!(act.head(), c3);
        assert_eq!(
            runner.count(K::FetchTip),
            2,
            "the branch first, and the tag when the host has no such branch"
        );
        assert_eq!(
            act.git_in(&["cat-file", "-t", "refs/noted/tip"]),
            "tag",
            "refs/noted/tip holds the tag object; the pin is the commit it names"
        );
    }

    #[test]
    fn a_branch_wins_over_a_tag_of_the_same_name() {
        let (sb, [c1, c2, _c3]) = source3("branch-and-tag");
        sb.git(&sb.work, &["tag", "release", &c1]);
        sb.git(&sb.work, &["branch", "release", &c2]);
        sb.publish();
        let act = Act::new(sb, &format!("{ADDRESS}#release"), None);
        let runner = Logged::new(&act.sb);

        let out = act.clone(&runner).expect("clone");
        assert_eq!(
            out,
            CloneOutcome::Cloned {
                commit: c2.clone(),
                pinned: true
            },
            "the branch, not the tag at the first commit"
        );

        act.sb.git(&act.sb.work, &["switch", "-q", "release"]);
        let c4 = advance(&act.sb, "four.txt");
        act.sb.git(&act.sb.work, &["switch", "-q", "main"]);
        act.sb.publish();
        runner.forget();
        let out = act.update(&runner, None).expect("update");
        assert_eq!(
            out,
            UpdateOutcome::Pinned {
                commit: c4.clone(),
                moved: true
            }
        );
        assert_eq!(runner.count(K::FetchTip), 1, "the branch was found first");
        assert_eq!(act.git_in(&["rev-parse", "refs/tags/release^{commit}"]), c1);
        assert_eq!(act.head(), c4);
    }

    #[test]
    fn a_reference_that_is_gone_keeps_the_pin_and_the_clone() {
        let (sb, [.., c3]) = source3("ref-gone");
        sb.git(&sb.work, &["branch", "gone", &c3]);
        sb.publish();
        let act = Act::new(sb, &format!("{ADDRESS}#gone"), None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        act.sb.git(&act.sb.work, &["branch", "-q", "-D", "gone"]);
        act.sb.publish();
        let (item, head) = (act.item_bytes(), act.head());
        runner.forget();

        let failure = act.update(&runner, None).expect_err("the branch is gone");
        assert!(matches!(failure, GitFailure::Git(_)), "{failure:?}");
        assert_eq!(
            failure.to_string(),
            "the branch or tag 'gone' is not in the repository"
        );
        assert_eq!(runner.count(K::FetchTip), 2, "the branch, then the tag");
        assert_eq!((act.item_bytes(), act.head()), (item, head));
        assert!(matches!(act.state(&runner), CloneState::AtPin { .. }));
    }

    #[test]
    fn update_to_a_commit_the_clone_has_or_the_host_hands_out() {
        let (sb, [_c1, c2, c3]) = source3("update-to");
        let hidden = hidden_commit(&sb);
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        assert!(
            act.try_git(&["cat-file", "-e", &hidden]).status.code() != Some(0),
            "the clone does not have the hidden commit"
        );

        // A commit the clone has: no fetch at all.
        runner.forget();
        let out = act.update(&runner, Some(&c2)).expect("to c2");
        assert_eq!(
            out,
            UpdateOutcome::Pinned {
                commit: c2.clone(),
                moved: true
            }
        );
        assert_eq!((act.pin(), act.head()), (Some(c2.clone()), c2.clone()));
        assert!(!runner.ran(K::FetchTip) && !runner.ran(K::FetchCommit));

        // A commit that no branch holds: the tip first, then the commit by its id (C3b).
        runner.forget();
        let out = act
            .update(&runner, Some(&hidden))
            .expect("to the hidden commit");
        assert_eq!(
            out,
            UpdateOutcome::Pinned {
                commit: hidden.clone(),
                moved: true
            }
        );
        assert_eq!(
            (act.pin(), act.head()),
            (Some(hidden.clone()), hidden.clone())
        );
        assert_eq!(runner.count(K::FetchTip), 1);
        assert_eq!(runner.count(K::FetchCommit), 1);
        assert_eq!(act.git_in(&["rev-parse", "refs/noted/pin"]), hidden);

        // A commit that nobody has: the pin stays.
        let nobody = "0123456789abcdef0123456789abcdef01234567";
        let (item, head) = (act.item_bytes(), act.head());
        let failure = act
            .update(&runner, Some(nobody))
            .expect_err("nobody has it");
        let text = failure.to_string();
        assert!(
            text.starts_with("the commit 0123456 is not in the clone and the host did not give it"),
            "{text}"
        );
        assert_eq!((act.item_bytes(), act.head()), (item, head));
        assert_ne!(act.pin(), Some(c3));
    }

    /// A source in which a branch is named like the second commit and points at the first.
    fn source_with_a_branch_named_like_a_commit(name: &str) -> (Sandbox, [String; 3]) {
        let (sb, [c1, c2, c3]) = source3(name);
        sb.git(&sb.work, &["branch", &c2, &c1]);
        sb.publish();
        (sb, [c1, c2, c3])
    }

    #[test]
    fn a_new_clone_lands_on_the_pin_and_not_on_the_branch_that_is_named_like_it() {
        let (sb, [c1, c2, _c3]) = source_with_a_branch_named_like_a_commit("branch-like-pin");
        let act = Act::new(sb, ADDRESS, Some(&c2));
        let runner = Logged::new(&act.sb);
        let out = act.clone(&runner).expect("clone");
        assert_eq!(
            out,
            CloneOutcome::Cloned {
                commit: c2.clone(),
                pinned: false
            }
        );
        assert_eq!(act.head(), c2, "not the first commit that the branch names");
        let branch = act.git_in(&["rev-parse", &format!("refs/remotes/origin/{c2}")]);
        assert_eq!(branch, c1, "the clone has the branch, and it names c1");
    }

    #[test]
    fn update_to_lands_on_the_commit_and_not_on_the_branch_that_is_named_like_it() {
        let (sb, [c1, c2, c3]) = source_with_a_branch_named_like_a_commit("branch-like-to");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        assert_eq!(act.head(), c3);
        let out = act.update(&runner, Some(&c2)).expect("update --to");
        assert_eq!(
            out,
            UpdateOutcome::Pinned {
                commit: c2.clone(),
                moved: true
            }
        );
        assert_eq!((act.pin(), act.head()), (Some(c2.clone()), c2.clone()));
        assert_ne!(act.head(), c1);
    }

    #[test]
    fn a_pin_that_nobody_has_leaves_the_clone_at_the_tip_and_the_item_as_it_was() {
        let (sb, [.., c3]) = source3("pin-missing");
        let nobody = "0123456789abcdef0123456789abcdef01234567";
        let act = Act::new(sb, ADDRESS, Some(nobody));
        let runner = Logged::new(&act.sb);
        let before = act.store_files();
        let out = act.clone(&runner).expect("clone");
        assert_eq!(out, CloneOutcome::PinMissing);
        assert_eq!(act.head(), c3, "the clone is kept, at the tip");
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.pin().as_deref(), Some(nobody));
        assert_eq!(runner.count(K::FetchCommit), 1, "the host was asked once");

        match act.state(&runner) {
            CloneState::PinMissing { pin, .. } => assert_eq!(pin, nobody),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            act.clone(&runner).expect("again"),
            CloneOutcome::PinMissing,
            "an existing clone with a missing pin says so, and writes nothing"
        );
        assert_eq!(act.changed_since(&before), BTreeSet::new());
    }

    // -----------------------------------------------------------------------------------------
    // what a move may touch: tracked changes, an operation, a HEAD that no ref holds
    // -----------------------------------------------------------------------------------------

    fn not_moved_by_update(out: UpdateOutcome, commit: &str) -> String {
        match out {
            UpdateOutcome::PinnedNotMoved {
                commit: pinned,
                why,
            } => {
                assert_eq!(pinned, commit);
                why
            }
            other => panic!("{other:?}"),
        }
    }

    fn not_moved_by_clone(out: CloneOutcome) -> String {
        match out {
            CloneOutcome::NotMoved(text) => text,
            other => panic!("{other:?}"),
        }
    }

    const TRACKED: &str =
        "the clone has tracked changes (or commits on no branch); nothing was moved";

    #[test]
    fn a_dirty_tree_is_pinned_by_update_and_moved_by_nobody() {
        let (sb, [.., c3]) = source3("dirty");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        let readme = act.dir().join("README");
        fs::write(&readme, "my edit\n").expect("edit");
        let c4 = advance(&act.sb, "four.txt");
        let before = act.store_files();
        runner.forget();

        let why = not_moved_by_update(act.update(&runner, None).expect("update"), &c4);
        assert!(why.starts_with("tracked changes"), "{why}");
        assert_eq!(act.pin(), Some(c4.clone()), "update wrote the pin");
        only_item_changed(&act, &before);
        assert_eq!(act.head(), c3);
        assert_eq!(fs::read_to_string(&readme).expect("read"), "my edit\n");
        assert!(!act.dir().join("four.txt").exists());
        assert!(!runner.ran(K::Switch), "no move was tried");

        let before = act.store_files();
        runner.forget();
        let text = not_moved_by_clone(act.clone(&runner).expect("clone"));
        assert!(text.starts_with(TRACKED), "{text}");
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.head(), c3);
        assert_eq!(fs::read_to_string(&readme).expect("read"), "my edit\n");
        assert!(!runner.ran(K::Switch), "no move was tried");

        // The edit goes, and the same command moves.
        act.git_in(&["checkout", "-q", "--", "README"]);
        assert_eq!(
            act.clone(&runner).expect("clone"),
            CloneOutcome::Moved { commit: c4.clone() }
        );
        assert_eq!(act.head(), c4);
    }

    #[test]
    fn a_status_answer_past_the_bound_is_tracked_changes_and_nothing_moves() {
        // `git status` of so many changed files is longer than the runner keeps of an answer
        // (256 KiB): it comes back cut, headers first, and the bound check of `inspect` is what
        // reads it as tracked changes (the runner's exception for C5 is safe only because of it).
        let sb = Sandbox::new("many-changes");
        let names: Vec<String> = (0..1400)
            .map(|n| format!("many/{n:04}-{}", "x".repeat(100)))
            .collect();
        let files: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), "one\n")).collect();
        let c1 = sb.commit(&files, "many files");
        let c2 = sb.commit(&[("two.txt", "two\n")], "two");
        sb.publish();
        sb.use_source(ADDRESS, "");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        act.set_pin(Some(&c1));
        for name in &names {
            let path = act.dir().join(name);
            let mut text = fs::read_to_string(&path).expect("read");
            text.push_str("my edit\n");
            fs::write(path, text).expect("edit");
        }
        let status = act.try_git(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=no",
        ]);
        assert!(
            status.stdout.len() > noted_core::limits::GIT_MAX_OUTPUT_BYTES,
            "the setup needs a C5 answer past the bound, it has {} bytes",
            status.stdout.len()
        );

        let state = act.state(&runner);
        assert!(
            matches!(state, CloneState::Ahead { by: 1, .. }),
            "{state:?}"
        );
        assert!(flags_of(&state).tracked_changes, "{state:?}");

        let before = act.store_files();
        runner.forget();
        let text = not_moved_by_clone(act.clone(&runner).expect("clone"));
        assert!(text.starts_with(TRACKED), "{text}");
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.head(), c2);
        assert!(!runner.ran(K::Switch), "no move was tried");

        let c3 = advance(&act.sb, "three.txt");
        let before = act.store_files();
        runner.forget();
        let why = not_moved_by_update(act.update(&runner, None).expect("update"), &c3);
        assert!(why.starts_with("tracked changes"), "{why}");
        assert_eq!(act.pin(), Some(c3), "update wrote the pin");
        only_item_changed(&act, &before);
        assert_eq!(act.head(), c2, "HEAD did not move");
        assert!(!runner.ran(K::Switch), "no move was tried");
        let first = act.dir().join(&names[0]);
        assert!(
            fs::read_to_string(first)
                .expect("read")
                .ends_with("my edit\n"),
            "the edits are still there"
        );
    }

    /// Puts the clone (on `main` at the third commit) in the middle of an operation.
    type Begin = fn(&Act, &[String; 3]);

    fn begin_merge(act: &Act, c: &[String; 3]) {
        act.git_in(&["switch", "-q", "-c", "side", &c[0]]);
        user_commit(act, "side.txt");
        act.git_in(&["switch", "-q", "main"]);
        act.git_in(&["merge", "-q", "--no-commit", "--no-ff", "side"]);
    }

    fn begin_rebase(act: &Act, c: &[String; 3]) {
        act.git_in(&["switch", "-q", "-c", "side", &c[0]]);
        fs::write(act.dir().join("README"), "side\n").expect("write");
        act.git_in(&["add", "README"]);
        act.git_in(&["commit", "-q", "-m", "side"]);
        let rebase = act.try_git(&["rebase", "main"]);
        assert!(!rebase.status.success(), "the rebase stops on a conflict");
    }

    fn begin_bisect(act: &Act, c: &[String; 3]) {
        act.git_in(&["bisect", "start"]);
        act.git_in(&["bisect", "bad", "HEAD"]);
        act.git_in(&["bisect", "good", &c[0]]);
    }

    fn an_operation_is_named_and_nothing_moves(
        name: &str,
        operation: Operation,
        in_git_dir: &[&str],
        begin: Begin,
    ) {
        let (sb, c) = source3(name);
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        begin(&act, &c);
        let git_dir = act.dir().join(".git");
        let in_progress = || in_git_dir.iter().any(|name| git_dir.join(name).exists());
        assert!(in_progress(), "{in_git_dir:?} is in .git");
        let head = act.head();
        let c4 = advance(&act.sb, "four.txt");
        assert_eq!(flags_of(&act.state(&runner)).operation, Some(operation));

        runner.forget();
        let before = act.store_files();
        let why = not_moved_by_update(act.update(&runner, None).expect("update"), &c4);
        assert_eq!(why, format!("{operation} is in progress"));
        assert_eq!(act.pin(), Some(c4.clone()), "update wrote the pin");
        only_item_changed(&act, &before);
        assert_eq!(act.head(), head);
        assert!(!runner.ran(K::Switch), "no move was tried");
        assert!(in_progress(), "the operation is still there");

        runner.forget();
        let before = act.store_files();
        let text = not_moved_by_clone(act.clone(&runner).expect("clone"));
        assert_eq!(
            text,
            format!(
                "{operation} is in progress in the clone; finish or abort it first; nothing was moved"
            )
        );
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.head(), head);
        assert!(!runner.ran(K::Switch), "no move was tried");
        assert!(in_progress(), "the operation is still there");
    }

    #[test]
    fn a_merge_in_progress_is_named_and_nothing_moves() {
        an_operation_is_named_and_nothing_moves(
            "merge",
            Operation::Merge,
            &["MERGE_HEAD"],
            begin_merge,
        );
    }

    #[test]
    fn a_stopped_rebase_is_named_and_nothing_moves() {
        an_operation_is_named_and_nothing_moves(
            "rebase",
            Operation::Rebase,
            &["rebase-merge", "rebase-apply"],
            begin_rebase,
        );
    }

    #[test]
    fn a_bisect_in_progress_is_named_and_nothing_moves() {
        an_operation_is_named_and_nothing_moves(
            "bisect",
            Operation::Bisect,
            &["BISECT_LOG"],
            begin_bisect,
        );
    }

    #[test]
    fn a_head_that_no_ref_holds_is_never_moved_away_from_its_commits() {
        let (sb, [.., c3]) = source3("no-ref");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        act.git_in(&["switch", "-q", "--detach"]);
        let mine = user_commit(&act, "mine.txt");
        assert_eq!(act.holders(), "", "no ref holds the commit of the person");
        // A stash and the refs of a bisect hold it, and C7 does not count them.
        act.git_in(&["update-ref", "refs/stash", &mine]);
        act.git_in(&["update-ref", "refs/bisect/bad", &mine]);
        assert_eq!(act.holders().lines().count(), 2, "{}", act.holders());
        let state = act.state(&runner);
        assert!(flags_of(&state).head_on_no_ref, "{state:?}");

        let c4 = advance(&act.sb, "four.txt");
        let before = act.store_files();
        runner.forget();
        let why = not_moved_by_update(act.update(&runner, None).expect("update"), &c4);
        assert_eq!(why, "HEAD is on no branch or tag");
        assert_eq!(act.head(), mine);
        assert_eq!(act.pin(), Some(c4.clone()));
        only_item_changed(&act, &before);
        assert!(!runner.ran(K::Switch), "no move was tried");

        let before = act.store_files();
        let text = not_moved_by_clone(act.clone(&runner).expect("clone"));
        assert_eq!(text, TRACKED);
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.head(), mine);
        assert!(!runner.ran(K::Switch), "no move was tried");
        assert_eq!(act.git_in(&["rev-parse", "main"]), c3);

        // A branch that holds it: the same command moves, and the branch keeps the commit.
        act.git_in(&["branch", "keep"]);
        assert_eq!(
            act.clone(&runner).expect("clone"),
            CloneOutcome::Moved { commit: c4.clone() }
        );
        assert_eq!(act.git_in(&["rev-parse", "keep"]), mine);
        assert_eq!(act.head(), c4);
    }

    #[test]
    fn the_detached_head_that_noted_made_moves_again_and_a_commit_on_top_of_it_does_not() {
        let (sb, [.., c3]) = source3("own-head");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        assert_eq!(act.head(), c3);

        let c4 = advance(&act.sb, "four.txt");
        let out = act.update(&runner, None).expect("first update");
        assert_eq!(
            out,
            UpdateOutcome::Pinned {
                commit: c4.clone(),
                moved: true
            }
        );
        assert_eq!(act.branch(), None, "HEAD is detached at the tip");
        assert_eq!(
            act.holders(),
            "refs/noted/tip",
            "refs/remotes is as the clone left it: only noted's own ref holds HEAD"
        );
        let state = act.state(&runner);
        assert!(!flags_of(&state).head_on_no_ref, "{state:?}");

        let c5 = advance(&act.sb, "five.txt");
        let out = act.update(&runner, None).expect("second update");
        assert_eq!(
            out,
            UpdateOutcome::Pinned {
                commit: c5.clone(),
                moved: true
            }
        );
        assert_eq!(act.head(), c5);

        let mine = user_commit(&act, "mine.txt");
        assert_eq!(
            act.holders(),
            "",
            "a commit on top of it is held by nothing"
        );
        let c6 = advance(&act.sb, "six.txt");
        runner.forget();
        let why = not_moved_by_update(act.update(&runner, None).expect("third update"), &c6);
        assert_eq!(why, "HEAD is on no branch or tag");
        assert_eq!(act.head(), mine);
        assert!(!runner.ran(K::Switch), "no move was tried");
    }

    #[test]
    fn a_clone_at_a_pin_that_came_by_its_id_moves_when_the_pin_changes() {
        let (sb, [.., c3]) = source3("pin-by-id");
        let hidden = hidden_commit(&sb);
        let act = Act::new(sb, ADDRESS, Some(&hidden));
        let runner = Logged::new(&act.sb);
        let out = act.clone(&runner).expect("clone");
        assert_eq!(
            out,
            CloneOutcome::Cloned {
                commit: hidden.clone(),
                pinned: false
            }
        );
        assert_eq!(runner.count(K::FetchCommit), 1, "C3b brought the pin");
        assert_eq!(act.head(), hidden);
        assert_eq!(act.holders(), "refs/noted/pin");
        let state = act.state(&runner);
        assert!(!flags_of(&state).head_on_no_ref, "{state:?}");

        // Another device pinned the third commit: this clone is one ahead of it.
        act.set_pin(Some(&c3));
        assert!(matches!(
            act.state(&runner),
            CloneState::Ahead { by: 1, .. }
        ));
        assert_eq!(
            act.clone(&runner).expect("clone"),
            CloneOutcome::Moved { commit: c3.clone() }
        );
        assert_eq!(act.head(), c3);
    }

    #[test]
    fn history_rewritten_upstream_does_not_make_noteds_own_head_look_like_the_persons() {
        let (sb, [.., c3]) = source3("rewrite");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        let c4 = advance(&act.sb, "four.txt");
        let out = act.update(&runner, None).expect("update");
        assert_eq!(
            out,
            UpdateOutcome::Pinned {
                commit: c4.clone(),
                moved: true
            }
        );
        assert_eq!(
            act.holders(),
            "refs/noted/tip",
            "only the fetched ref holds it"
        );

        // The host throws the fourth commit away and publishes another one on the third.
        act.sb.git(&act.sb.work, &["reset", "-q", "--hard", &c3]);
        let c4b = advance(&act.sb, "four-again.txt");
        assert_ne!(c4b, c4);
        runner.forget();
        let out = act.update(&runner, None).expect("update after the rewrite");
        assert_eq!(
            out,
            UpdateOutcome::Pinned {
                commit: c4b.clone(),
                moved: true
            }
        );
        assert_eq!(act.head(), c4b);

        // What C7 would have said if it had run after the forced fetch of C3: no ref holds the
        // old commit any more. The verdict is taken before the fetch (§5.8).
        let after = act.git_in(&["for-each-ref", "--contains", &c4, "--format=%(refname)"]);
        assert_eq!(after, "", "after the fetch no ref holds the old HEAD");
        let kinds = runner.kinds();
        let at = |kind: K| kinds.iter().position(|ran| *ran == kind).expect("ran");
        assert!(
            at(K::Orphan) < at(K::FetchTip),
            "C7 ran before C3: {kinds:?}"
        );
    }

    // -----------------------------------------------------------------------------------------
    // what C5 does not show: ignored and untracked paths, and a directory git cannot read
    // -----------------------------------------------------------------------------------------

    /// Two commits: the second tracks `secret.env` and `build/out.o`, which the first ignores.
    fn source_that_tracks_ignored_paths(name: &str) -> (Sandbox, [String; 2]) {
        let sb = Sandbox::new(name);
        let c1 = sb.commit(
            &[(".gitignore", "secret.env\nbuild/\n"), ("README", "one\n")],
            "one",
        );
        sb.write("secret.env", b"upstream secret\n");
        sb.write("build/out.o", b"upstream object\n");
        sb.git(&sb.work, &["add", "-f", "secret.env", "build/out.o"]);
        sb.git(
            &sb.work,
            &["commit", "-q", "-m", "tracks the ignored paths"],
        );
        let c2 = sb.git(&sb.work, &["rev-parse", "HEAD"]);
        sb.publish();
        sb.use_source(ADDRESS, "");
        (sb, [c1, c2])
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).expect("read")
    }

    #[test]
    fn ignored_files_that_the_target_tracks_are_not_overwritten() {
        let (sb, [c1, c2]) = source_that_tracks_ignored_paths("ignored");
        let act = Act::new(sb, ADDRESS, Some(&c1));
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone at the first commit");
        assert_eq!(act.head(), c1);
        let secret = act.dir().join("secret.env");
        let object = act.dir().join("build/out.o");
        fs::write(&secret, "my secret\n").expect("write");
        fs::create_dir_all(object.parent().expect("parent")).expect("dir");
        fs::write(&object, "my object\n").expect("write");
        let ignored = act.git_in(&["status", "--porcelain", "--ignored"]);
        assert!(
            ignored.contains("!! secret.env") && ignored.contains("!! build/"),
            "{ignored}"
        );
        assert_eq!(
            act.git_in(&["status", "--porcelain", "--untracked-files=no"]),
            "",
            "C5 sees nothing, so the check is C4's own"
        );

        // §7.3a rows 1 and 2: the file and the directory that the target tracks.
        runner.forget();
        let before = act.store_files();
        let why = not_moved_by_update(act.update(&runner, None).expect("update"), &c2);
        assert!(why.starts_with("git said: "), "{why}");
        eprintln!("update said: {why}");
        assert_eq!(runner.count(K::Switch), 1, "C4 was tried, and git refused");
        assert_eq!(act.pin(), Some(c2.clone()), "update wrote the pin");
        only_item_changed(&act, &before);
        assert_eq!(act.head(), c1);
        assert_eq!(read(&secret), "my secret\n");
        assert_eq!(read(&object), "my object\n");

        runner.forget();
        let before = act.store_files();
        let text = not_moved_by_clone(act.clone(&runner).expect("clone"));
        assert!(text.starts_with("nothing was moved: git said "), "{text}");
        eprintln!("clone said: {text}");
        assert_eq!(runner.count(K::Switch), 1);
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.head(), c1);
        assert_eq!(read(&secret), "my secret\n");
        assert_eq!(read(&object), "my object\n");

        // The person moves them away, and the same command moves the clone.
        fs::remove_file(&secret).expect("remove");
        fs::remove_dir_all(object.parent().expect("parent")).expect("remove");
        assert_eq!(
            act.clone(&runner).expect("clone"),
            CloneOutcome::Moved { commit: c2.clone() }
        );
        assert_eq!(read(&secret), "upstream secret\n");
    }

    #[test]
    fn an_untracked_file_in_the_way_is_not_overwritten() {
        let sb = Sandbox::new("untracked");
        let c1 = sb.commit(&[("README", "one\n")], "one");
        let c2 = sb.commit(&[("notes.txt", "upstream notes\n")], "two");
        sb.publish();
        sb.use_source(ADDRESS, "");
        let act = Act::new(sb, ADDRESS, Some(&c1));
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone at the first commit");
        let notes = act.dir().join("notes.txt");
        fs::write(&notes, "my notes\n").expect("write");

        runner.forget();
        let before = act.store_files();
        let why = not_moved_by_update(act.update(&runner, None).expect("update"), &c2);
        assert!(why.starts_with("git said: "), "{why}");
        eprintln!("update said: {why}");
        assert_eq!(act.pin(), Some(c2.clone()));
        only_item_changed(&act, &before);
        assert_eq!(
            (act.head(), read(&notes)),
            (c1.clone(), "my notes\n".into())
        );

        let before = act.store_files();
        let text = not_moved_by_clone(act.clone(&runner).expect("clone"));
        assert!(text.starts_with("nothing was moved: git said "), "{text}");
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!((act.head(), read(&notes)), (c1, "my notes\n".into()));

        fs::remove_file(&notes).expect("remove");
        assert_eq!(
            act.clone(&runner).expect("clone"),
            CloneOutcome::Moved { commit: c2 }
        );
        assert_eq!(read(&notes), "upstream notes\n");
    }

    /// Restores the mode of a directory when it goes out of scope, so that a failed case does
    /// not leave a directory that nobody can remove.
    struct Unreadable(PathBuf);

    impl Drop for Unreadable {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }

    #[test]
    fn a_directory_that_git_cannot_read_stops_the_move() {
        let sb = Sandbox::new("unreadable");
        sb.commit(&[("README", "one\n"), ("sub/s.txt", "sub\n")], "one");
        sb.commit(&[("two.txt", "two\n")], "two");
        sb.publish();
        sb.use_source(ADDRESS, "");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        act.clone(&runner).expect("clone");
        let head = act.head();
        let c3 = advance(&act.sb, "three.txt");

        let sub = act.dir().join("sub");
        let _restore = Unreadable(sub.clone());
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o000)).expect("chmod");
        assert!(
            fs::read_dir(&sub).is_err(),
            "this case needs a user that cannot read a directory of mode 000 (not root)"
        );
        let before = act.store_files();
        runner.forget();
        let why = not_moved_by_update(act.update(&runner, None).expect("update"), &c3);
        eprintln!("update said: {why}");
        assert!(why.starts_with("tracked changes; git said: "), "{why}");
        assert!(why.contains("Permission denied"), "{why}");
        assert_eq!(act.pin(), Some(c3.clone()));
        assert_eq!(act.head(), head);
        assert!(!runner.ran(K::Switch), "no move was tried");
        assert_eq!(
            act.changed_since(&before),
            BTreeSet::from([act.item_rel()]),
            "the one write, as for every update that pins"
        );

        let before = act.store_files();
        let text = not_moved_by_clone(act.clone(&runner).expect("clone"));
        eprintln!("clone said: {text}");
        assert!(text.starts_with(TRACKED), "{text}");
        assert!(text.contains("Permission denied"), "{text}");
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.head(), head);

        fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).expect("chmod");
        assert_eq!(
            act.clone(&runner).expect("clone"),
            CloneOutcome::Moved { commit: c3 }
        );
    }

    // -----------------------------------------------------------------------------------------
    // supervision through the actions: the lock, a timeout, a cancel, a kill, the size
    // -----------------------------------------------------------------------------------------

    /// Runs `action` in this thread and cancels it as soon as the upload side of the source has
    /// started. Returns the result, how long the action took to return after the cancel, and the
    /// process group that the hook recorded.
    fn run_then_cancel<T>(
        group_file: &Path,
        action: impl FnOnce(&Cancel) -> T,
    ) -> (T, Duration, Group) {
        run_then_cancel_after(group_file, group_file, action)
    }

    /// As [`run_then_cancel`], but the cancel waits for `ready` instead of the group file: for a
    /// hook that records its group first and does something else (here: ignores TERM) after it.
    fn run_then_cancel_after<T>(
        ready: &Path,
        group_file: &Path,
        action: impl FnOnce(&Cancel) -> T,
    ) -> (T, Duration, Group) {
        let cancel = Cancel::new();
        let cancelled_at = Mutex::new(None);
        let result = thread::scope(|scope| {
            scope.spawn(|| {
                let started = wait_for(ready, START);
                *cancelled_at.lock().expect("time") = Some(Instant::now());
                cancel.cancel();
                assert!(started.is_some(), "the sleeping upload-pack did not start");
            });
            action(&cancel)
        });
        let after = cancelled_at
            .lock()
            .expect("time")
            .expect("cancelled")
            .elapsed();
        let group = Group::from_file(group_file, Duration::from_secs(1)).expect("group file");
        (result, after, group)
    }

    /// The timeouts of the two cases that need the upload side to be running when the time is up.
    /// A case begins with one second and goes on to a longer time only after a run in which the
    /// host had not started yet (nothing of the behaviour was shown then): under a load of 70 on
    /// 14 cores the hook of the host started up to 3.8 s after the call began, which is more than
    /// three runs of one second can wait for. The claim of each run is the same.
    const TIMEOUT_STEPS: [u64; 3] = [1, 3, 9];

    fn seconds_words(secs: u64) -> String {
        format!("{secs} second{}", if secs == 1 { "" } else { "s" })
    }

    /// How long after `began` the hook of the upload side recorded its group: the log of the
    /// timed cases shows how much of their second the start of the host took.
    fn started_after(group_file: &Path, began: SystemTime) -> Option<Duration> {
        let written = fs::metadata(group_file).ok()?.modified().ok()?;
        written.duration_since(began).ok()
    }

    /// A clone of `source3` that has a sleeping upload side, and a new commit upstream so that
    /// an update has something to fetch.
    fn act_with_a_sleeping_host(name: &str, hook: &str, cloned: bool) -> (Act, PathBuf, String) {
        let (sb, _) = source3(name);
        let act = Act::new(sb, ADDRESS, None);
        let tip = if cloned {
            act.clone(&Logged::new(&act.sb)).expect("clone");
            advance(&act.sb, "four.txt")
        } else {
            String::new()
        };
        let (config, group_file) = act.sb.upload_hook(hook);
        act.sb.use_source(ADDRESS, &config);
        (act, group_file, tip)
    }

    #[test]
    fn a_second_action_on_a_busy_clone_stops_at_the_lock_after_c0() {
        let (act, group_file, _tip) = act_with_a_sleeping_host("busy", SLEEPING_HOOK, true);
        let (first, second) = (Logged::new(&act.sb), Logged::new(&act.sb));
        let target = act.target();
        let (head, item) = (act.head(), act.item_bytes());
        let update = UpdateOptions {
            to: None,
            mode: Mode::Batch,
        };

        // Two actions at once, as two threads of this process: each action opens the lock file
        // itself, and `flock(2)` locks belong to the open file description, so the second
        // conflicts with the first exactly as a second process would (no re-exec is needed to
        // show it; `actions.rs` shows the same conflict against a lock held by the test itself).
        let cancel = Cancel::new();
        let (started, busy, first_result) = thread::scope(|scope| {
            let worker = scope.spawn(|| {
                update_repository(
                    &first,
                    &act.store,
                    &target,
                    update.clone(),
                    &cancel,
                    &mut |_| {},
                )
            });
            let started = Group::from_file(&group_file, START);
            let busy = started.as_ref().map(|_| {
                (
                    clone_repository(
                        &second,
                        &act.store,
                        &target,
                        batch(),
                        &Cancel::new(),
                        &mut |_| {},
                    ),
                    update_repository(
                        &second,
                        &act.store,
                        &target,
                        update.clone(),
                        &Cancel::new(),
                        &mut |_| {},
                    ),
                )
            });
            cancel.cancel();
            let first_result = worker.join().expect("the first action did not panic");
            (started, busy, first_result)
        });
        let group = started.expect("the sleeping upload-pack did not start");
        let (busy_clone, busy_update) = busy.expect("the second actions ran");
        eprintln!("second clone: {busy_clone:?}; second update: {busy_update:?}");
        for failure in [
            busy_clone.expect_err("clone"),
            busy_update.expect_err("update"),
        ] {
            assert!(matches!(failure, GitFailure::Busy), "{failure:?}");
            assert_eq!(
                failure.to_string(),
                "another noted process is working on this clone"
            );
        }
        assert_eq!(
            second.kinds(),
            [K::Version, K::Version],
            "each second action ran C0 and stopped at the lock"
        );
        assert!(
            matches!(first_result, Err(GitFailure::Stopped)),
            "{first_result:?}"
        );
        group.assert_gone("busy");
        assert_eq!((act.head(), act.item_bytes()), (head, item));

        // The lock went with the first action: the next one runs.
        act.sb.use_source(ADDRESS, "");
        let out = act.update(&Logged::new(&act.sb), None).expect("update");
        assert!(
            matches!(out, UpdateOutcome::Pinned { moved: true, .. }),
            "{out:?}"
        );
    }

    #[test]
    fn a_clone_that_takes_longer_than_its_time_is_stopped_and_leaves_nothing() {
        let (act, group_file, _) = act_with_a_sleeping_host("timeout-clone", SLEEPING_HOOK, false);
        let before = act.store_files();
        for (attempt, secs) in (1..).zip(TIMEOUT_STEPS) {
            let limit = Duration::from_secs(secs);
            let runner = Logged::with_timeout(&act.sb, K::Clone, limit);
            let _ = fs::remove_file(&group_file);
            let (began, started) = (SystemTime::now(), Instant::now());
            let failure = act.clone(&runner).expect_err("the clone takes too long");
            let elapsed = started.elapsed();
            eprintln!(
                "timeout (attempt {attempt}): returned after {elapsed:?}, the upload side \
                 started {:?} after the call began",
                started_after(&group_file, began)
            );
            assert!(
                matches!(failure, GitFailure::TimedOut(stopped) if stopped == limit),
                "{failure:?}"
            );
            assert_eq!(
                failure.to_string(),
                format!(
                    "git took longer than {} and was stopped",
                    seconds_words(secs)
                )
            );
            assert!(elapsed >= limit && elapsed < limit + Duration::from_secs(7));
            assert!(!act.new_dir().exists() && !act.dir().exists());
            assert_eq!(act.changed_since(&before), BTreeSet::new());
            assert_eq!(act.pin(), None);
            let Some(group) = Group::from_file(&group_file, Duration::from_millis(300)) else {
                eprintln!("timeout (attempt {attempt}): the upload side had not started; again");
                continue;
            };
            group.assert_gone("clone timeout");
            return;
        }
        panic!("the sleeping upload-pack did not start within {TIMEOUT_STEPS:?} s");
    }

    #[test]
    fn an_update_that_takes_longer_than_its_time_is_stopped_and_pins_nothing() {
        let (act, group_file, _) = act_with_a_sleeping_host("timeout-update", SLEEPING_HOOK, true);
        let (head, item) = (act.head(), act.item_bytes());
        for (attempt, secs) in (1..).zip(TIMEOUT_STEPS) {
            let limit = Duration::from_secs(secs);
            let runner = Logged::with_timeout(&act.sb, K::FetchTip, limit);
            let _ = fs::remove_file(&group_file);
            let (began, started) = (SystemTime::now(), Instant::now());
            let failure = act
                .update(&runner, None)
                .expect_err("the fetch takes too long");
            let elapsed = started.elapsed();
            eprintln!(
                "timeout (attempt {attempt}): returned after {elapsed:?}, the upload side \
                 started {:?} after the call began",
                started_after(&group_file, began)
            );
            assert!(
                matches!(failure, GitFailure::TimedOut(stopped) if stopped == limit),
                "{failure:?}"
            );
            assert!(elapsed >= limit && elapsed < limit + Duration::from_secs(7));
            assert_eq!((act.head(), act.item_bytes()), (head.clone(), item.clone()));
            assert!(!runner.ran(K::Switch), "no move was tried");
            let Some(group) = Group::from_file(&group_file, Duration::from_millis(300)) else {
                eprintln!("timeout (attempt {attempt}): the upload side had not started; again");
                continue;
            };
            group.assert_gone("update timeout");
            return;
        }
        panic!("the sleeping upload-pack did not start within {TIMEOUT_STEPS:?} s");
    }

    #[test]
    fn a_cancel_stops_a_clone_and_leaves_no_clone_no_pin_and_no_child() {
        let (act, group_file, _) = act_with_a_sleeping_host("cancel-clone", SLEEPING_HOOK, false);
        let runner = Logged::new(&act.sb);
        let before = act.store_files();
        let (result, after, group) = run_then_cancel(&group_file, |cancel| {
            act.clone_with(&runner, batch(), cancel)
        });
        eprintln!("cancel: returned {after:?} after the cancel");
        assert!(matches!(result, Err(GitFailure::Stopped)), "{result:?}");
        assert!(after < Duration::from_secs(5), "{after:?}");
        group.assert_gone("cancel of a clone");
        assert!(!act.new_dir().exists() && !act.dir().exists());
        assert_eq!(act.repos_names(), Vec::<String>::new());
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.pin(), None);
    }

    #[test]
    fn a_cancel_stops_an_update_before_its_pin_and_leaves_the_clone_as_it_was() {
        let (act, group_file, _) = act_with_a_sleeping_host("cancel-update", SLEEPING_HOOK, true);
        let runner = Logged::new(&act.sb);
        let (head, item, pin) = (act.head(), act.item_bytes(), act.pin());
        let (result, after, group) =
            run_then_cancel(&group_file, |cancel| act.update_with(&runner, None, cancel));
        eprintln!("cancel: returned {after:?} after the cancel");
        assert!(matches!(result, Err(GitFailure::Stopped)), "{result:?}");
        assert!(after < Duration::from_secs(5), "{after:?}");
        group.assert_gone("cancel of an update");
        assert_eq!((act.head(), act.item_bytes(), act.pin()), (head, item, pin));
        assert!(!runner.ran(K::Switch), "no move was tried");
    }

    #[test]
    fn a_clone_whose_helper_ignores_term_is_killed_and_its_new_directory_removed() {
        // `trap '' TERM` is inherited by what the hook starts: only KILL can end them. The hook
        // records its group before it runs this body, so the cancel waits for `ready`, which the
        // body writes after the trap: a cancel that came between the two would end the hook by
        // TERM at once and show nothing of the grace.
        let hook = "trap '' TERM\necho ready > \"$(dirname \"$0\")/ready\"\nsleep 30\nexec \"$@\"";
        let (act, group_file, _) = act_with_a_sleeping_host("killed", hook, false);
        let ready = group_file.with_file_name("ready");
        let runner = Logged::new(&act.sb);
        let before = act.store_files();
        let (result, after, group) = run_then_cancel_after(&ready, &group_file, |cancel| {
            act.clone_with(&runner, batch(), cancel)
        });
        eprintln!("kill: returned {after:?} after the cancel");
        assert!(matches!(result, Err(GitFailure::Stopped)), "{result:?}");
        assert!(
            after >= limits::GIT_STOP_GRACE - Duration::from_millis(100),
            "{after:?} is before the grace of TERM ended"
        );
        assert!(
            after < limits::GIT_STOP_GRACE + Duration::from_secs(10),
            "{after:?}"
        );
        group.assert_gone("kill after the grace");
        assert!(
            !act.new_dir().exists() && !act.dir().exists(),
            "git cannot clean up after a KILL: the action removed .new-ITEMID-RID"
        );
        assert_eq!(act.changed_since(&before), BTreeSet::new());
    }

    #[test]
    fn what_a_killed_noted_left_behind_is_removed_by_the_next_clone_and_nothing_else() {
        let (sb, [.., c3]) = source3("leftover");
        let act = Act::new(sb, ADDRESS, None);
        let repos = act.calls().repos_dir().to_path_buf();
        let new = act.new_dir();
        fs::create_dir_all(new.join(".git/objects")).expect("dir");
        fs::write(new.join(".git/HEAD"), "ref: refs/heads/main\n").expect("write");
        fs::write(new.join("half.txt"), "half\n").expect("write");
        let sibling = repos.join("not-ours");
        fs::create_dir_all(&sibling).expect("dir");
        fs::write(sibling.join("keep.txt"), "keep\n").expect("write");

        let runner = Logged::new(&act.sb);
        let out = act.clone(&runner).expect("clone");
        assert_eq!(
            out,
            CloneOutcome::Cloned {
                commit: c3,
                pinned: true
            }
        );
        assert!(!act.new_dir().exists());
        assert!(
            !act.dir().join("half.txt").exists(),
            "the clone was made again, not finished from what was there"
        );
        assert_eq!(read(&sibling.join("keep.txt")), "keep\n");
        assert_eq!(
            act.repos_names(),
            vec![format!("{}-{}", act.item, act.rid), "not-ours".to_string()]
        );
    }

    #[test]
    fn a_clone_past_the_size_limit_is_removed_and_writes_no_pin() {
        let sb = Sandbox::new("too-big");
        big_source(&sb);
        sb.use_source(ADDRESS, "");
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        let before = act.store_files();
        let opts = CloneOptions {
            max_bytes: Some(SMALL_LIMIT),
            ..batch()
        };
        let failure = act
            .clone_with(&runner, opts, &Cancel::new())
            .expect_err("too big");
        assert!(
            matches!(failure, GitFailure::TooBig(limit) if limit == SMALL_LIMIT),
            "{failure:?}"
        );
        assert_eq!(
            failure.to_string(),
            "the clone passed 4 KiB and was stopped; use --depth 1, or --max-size 16K"
        );
        assert!(!act.new_dir().exists() && !act.dir().exists());
        assert_eq!(act.changed_since(&before), BTreeSet::new());
        assert_eq!(act.pin(), None);

        // Without the limit the same command makes the clone.
        let out = act.clone(&runner).expect("clone");
        assert!(
            matches!(out, CloneOutcome::Cloned { pinned: true, .. }),
            "{out:?}"
        );
    }

    #[test]
    fn a_clone_that_grows_past_the_limit_while_it_runs_is_stopped_and_removed() {
        let sb = Sandbox::new("growing");
        big_source(&sb);
        let (config, group_file) = sb.upload_hook("\"$@\" | { head -c 60000; sleep 30; }");
        sb.use_source(ADDRESS, &config);
        let act = Act::new(sb, ADDRESS, None);
        let runner = Logged::new(&act.sb);
        let before = act.store_files();
        let opts = CloneOptions {
            max_bytes: Some(SMALL_LIMIT),
            ..batch()
        };
        let started = Instant::now();
        let failure = act
            .clone_with(&runner, opts, &Cancel::new())
            .expect_err("too big");
        eprintln!("size: returned after {:?}", started.elapsed());
        assert!(
            matches!(failure, GitFailure::TooBig(limit) if limit == SMALL_LIMIT),
            "{failure:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(20));
        let group = Group::from_file(&group_file, Duration::from_secs(1)).expect("group file");
        group.assert_gone("size limit");
        assert!(!act.new_dir().exists() && !act.dir().exists());
        assert_eq!(act.changed_since(&before), BTreeSet::new());
    }
}
