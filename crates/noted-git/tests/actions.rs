//! `inspect`, `clone_repository` and `update_repository` against `FakeGit` (`DESIGN.md` §5.8,
//! `repositories.md` §7): the order of the calls, the one write of the pin, the lock, what a cancel
//! leaves, and the one deletion. The same actions against a real `git` are in `real_git.rs`.
//!
//! * `FakeGit` answers; it does not make a directory. `Scripted` wraps it and, on C1, makes the
//!   `.new-ITEMID-RID` directory that a real `git clone` would have made (the action renames it).
//! * Every store is a copy of `tests/fixtures/store-v12` in a temporary directory.
//! * The lock is held from a second open file description in this process. `flock(2)` locks belong
//!   to the open file description, so a second `open` of the same file conflicts with the first
//!   one even in one process: the case reaches the lock code of the action exactly as another
//!   process would. `real_git.rs` runs two actions at once against a real `git`.

#![forbid(unsafe_code)]
#![cfg(unix)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use noted_core::ops::{self, NewRepository, PinChange, RepositoryPatch};
use noted_core::repository::RepoInput;
use noted_core::{Expect, Hash, Index, ItemId, Resource, Store};
use noted_git::{
    CallKind as K, Calls, Cancel, CloneOptions, CloneOutcome, CloneState, FakeAnswer, FakeGit,
    GitCall, GitError, GitFailure, GitOutput, GitRunner, Mode, Operation, Target, UpdateOptions,
    UpdateOutcome, audit, clone_repository, inspect, update_repository,
};
use rustix::fs::{FlockOperation, Mode as FileMode, OFlags, flock};

const NOTE: &str = "01M8RQKRF80000000000000001";
const ADDRESS: &str = "https://example.org/team/repo.git";
const H1: &str = "1111111111111111111111111111111111111111";
const H2: &str = "2222222222222222222222222222222222222222";
const H3: &str = "3333333333333333333333333333333333333333";

static SERIAL: AtomicU32 = AtomicU32::new(0);

// ---------------------------------------------------------------------------------------------
// A store with one repository, and a runner that makes `.new-` as git does
// ---------------------------------------------------------------------------------------------

type Files = BTreeMap<PathBuf, Vec<u8>>;

fn files(root: &Path) -> Files {
    fn walk(root: &Path, sub: &Path, out: &mut Files) {
        for entry in fs::read_dir(root.join(sub)).unwrap() {
            let entry = entry.unwrap();
            let rel = sub.join(entry.file_name());
            if entry.file_type().unwrap().is_symlink() {
                // A link is listed by where it points and never followed.
                let target = fs::read_link(entry.path()).unwrap();
                out.insert(rel, target.into_os_string().into_encoded_bytes());
            } else if entry.file_type().unwrap().is_dir() {
                walk(root, &rel, out);
            } else {
                out.insert(rel, fs::read(entry.path()).unwrap());
            }
        }
    }
    let mut out = Files::new();
    walk(root, Path::new(""), &mut out);
    out
}

struct Bed {
    root: PathBuf,
    store: Store,
    item: ItemId,
    rid: String,
}

impl Bed {
    /// A copy of `store-v12` with one repository resource on the note: `typed` is what a person
    /// typed (`ADDRESS` or `ADDRESS#ref`), `pin` the pin it has.
    fn new(name: &str, typed: &str, pin: Option<&str>) -> Bed {
        let root = Bed::root(name);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12");
        for (rel, bytes) in files(&fixture) {
            let dest = root.join(rel);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            fs::write(dest, bytes).unwrap();
        }
        let store = Store::open(&root).unwrap();
        let item: ItemId = NOTE.parse().unwrap();
        let seen = ops::load_item(&store, &item).unwrap().1;
        let (rid, _) = ops::add_repository(
            &store,
            &item,
            NewRepository {
                input: RepoInput::parse(typed).unwrap(),
                title: None,
                note: None,
            },
            Expect::Hash(seen),
            "test",
        )
        .unwrap();
        let bed = Bed {
            root,
            store,
            item,
            rid,
        };
        if let Some(pin) = pin {
            bed.set_pin(Some(pin));
        }
        bed
    }

    fn root(name: &str) -> PathBuf {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let n = SERIAL.fetch_add(1, Ordering::SeqCst);
        let root = base.join(format!(
            "noted-git-actions-{}-{n}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn set_pin(&self, pin: Option<&str>) {
        let r = self.resource();
        let change = PinChange {
            address: r.git.clone().unwrap(),
            git_ref: r.git_ref.clone(),
            pin: pin.map(str::to_owned),
        };
        ops::pin_repository(
            &self.store,
            &self.item,
            &self.rid,
            change,
            self.seen(),
            "test",
        )
        .unwrap();
    }

    fn seen(&self) -> Expect {
        Expect::Hash(self.hash())
    }

    fn hash(&self) -> Hash {
        ops::load_item(&self.store, &self.item).unwrap().1
    }

    fn resource(&self) -> Resource {
        let (item, _) = ops::load_item(&self.store, &self.item).unwrap();
        item.resource(&self.rid).unwrap().clone()
    }

    /// What a front end hands over: the stored parts and the hash it saw.
    fn target(&self) -> Target {
        let r = self.resource();
        Target {
            item: self.item,
            rid: self.rid.clone(),
            address: r.git.unwrap(),
            git_ref: r.git_ref,
            pin: r.git_pin,
            hash: self.hash(),
        }
    }

    fn calls(&self) -> Calls {
        Calls::new(self.store.dir(), &self.item, &self.rid, Mode::Batch).unwrap()
    }

    fn clone_dir(&self) -> PathBuf {
        self.calls().clone_dir()
    }

    fn new_dir(&self) -> PathBuf {
        self.calls().new_dir()
    }

    /// A directory that `inspect` takes for a clone: the answers of `FakeGit` say the rest.
    fn make_clone(&self) {
        let git = self.clone_dir().join(".git");
        fs::create_dir_all(&git).unwrap();
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(self.clone_dir().join("mine.txt"), "my own file\n").unwrap();
    }

    /// The bytes of the whole store, `.noted/` (the clones, the locks, the device state) apart.
    fn snapshot(&self) -> Files {
        files(&self.root)
            .into_iter()
            .filter(|(path, _)| !path.starts_with(".noted"))
            .collect()
    }

    fn changed_since(&self, before: &Files) -> BTreeSet<String> {
        let after = self.snapshot();
        before
            .keys()
            .chain(after.keys())
            .filter(|path| before.get(*path) != after.get(*path))
            .map(|path| path.display().to_string())
            .collect()
    }

    /// The file of the item: the one path that the write of a pin may change.
    fn item_file(&self) -> String {
        format!("items/{}.md", self.item)
    }

    fn run_clone(&self, runner: &Scripted) -> Result<CloneOutcome, GitFailure> {
        self.run_clone_with(runner, &self.target(), &Cancel::new())
    }

    fn run_clone_with(
        &self,
        runner: &Scripted,
        t: &Target,
        cancel: &Cancel,
    ) -> Result<CloneOutcome, GitFailure> {
        let opts = CloneOptions {
            depth: None,
            max_bytes: None,
            mode: Mode::Batch,
        };
        clone_repository(runner, &self.store, t, opts, cancel, &mut |_| {})
    }

    fn run_update(&self, runner: &Scripted) -> Result<UpdateOutcome, GitFailure> {
        self.run_update_with(runner, &self.target(), None, &Cancel::new())
    }

    fn run_update_with(
        &self,
        runner: &Scripted,
        t: &Target,
        to: Option<&str>,
        cancel: &Cancel,
    ) -> Result<UpdateOutcome, GitFailure> {
        let opts = UpdateOptions {
            to: to.map(str::to_owned),
            mode: Mode::Batch,
        };
        update_repository(runner, &self.store, t, opts, cancel, &mut |_| {})
    }
}

impl Drop for Bed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

type Hook = Box<dyn Fn(usize, &GitCall) + Send + Sync>;

/// `FakeGit` with a log of calls, strict order (every answer names its kind), a directory that C1
/// leaves behind, and a hook that runs before and after a call, with the number of the call.
struct Scripted {
    fake: FakeGit,
    n: AtomicUsize,
    before: Hook,
    after: Hook,
}

type Step = (K, FakeAnswer);

impl Scripted {
    fn new(steps: Vec<Step>) -> Scripted {
        Scripted {
            fake: FakeGit::with_answers(steps.into_iter().map(|(kind, a)| a.expecting(kind))),
            n: AtomicUsize::new(0),
            before: Box::new(|_, _| {}),
            after: Box::new(|_, _| {}),
        }
    }

    fn before(mut self, hook: impl Fn(usize, &GitCall) + Send + Sync + 'static) -> Scripted {
        self.before = Box::new(hook);
        self
    }

    fn after(mut self, hook: impl Fn(usize, &GitCall) + Send + Sync + 'static) -> Scripted {
        self.after = Box::new(hook);
        self
    }

    /// The kinds that were called, in order, and no answer left over; every call audited.
    fn expect(&self, kinds: &[K]) {
        let seen = self.fake.kinds();
        assert_eq!(seen, kinds, "the calls");
        assert_eq!(self.fake.unused(), 0, "answers that nobody used");
        self.audited();
    }

    /// Every recorded call is one of C0 to C10, with the subcommands of the table, and the one
    /// `config` call is C6.
    fn audited(&self) {
        let allowed = [
            "--version",
            "clone",
            "rev-parse",
            "fetch",
            "switch",
            "status",
            "config",
            "for-each-ref",
            "merge-base",
            "rev-list",
        ];
        for call in self.fake.calls() {
            audit(&call).unwrap_or_else(|message| panic!("{:?}: {message}", call.kind));
            let words = subcommand(&call);
            assert!(allowed.contains(&words.as_str()), "{words}");
            assert_eq!(words == "config", call.kind == K::Origin, "{words}");
            if call.kind == K::Origin {
                let args = call.args_lossy();
                assert_eq!(
                    args[args.len() - 6..],
                    [
                        "config",
                        "--local",
                        "--includes",
                        "--get-all",
                        "-z",
                        "remote.origin.url"
                    ]
                );
            }
        }
    }

    fn calls(&self) -> Vec<GitCall> {
        self.fake.calls()
    }

    fn call(&self, kind: K) -> Vec<GitCall> {
        self.calls()
            .into_iter()
            .filter(|call| call.kind == kind)
            .collect()
    }
}

/// The directory a call works in: `--work-tree=DIR`, its second argument.
fn work_tree(call: &GitCall) -> String {
    call.args_lossy()[1]
        .strip_prefix("--work-tree=")
        .unwrap()
        .to_string()
}

fn subcommand(call: &GitCall) -> String {
    let args = call.args_lossy();
    if args[0] == "--version" {
        return args[0].clone();
    }
    let mut i = 0;
    while i < args.len() {
        if args[i] == "-c" {
            i += 2;
        } else if args[i].starts_with("--git-dir=") || args[i].starts_with("--work-tree=") {
            i += 1;
        } else {
            return args[i].clone();
        }
    }
    panic!("no subcommand in {args:?}");
}

impl GitRunner for Scripted {
    fn run(
        &self,
        call: &GitCall,
        cancel: &Cancel,
        line: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitError> {
        let n = self.n.fetch_add(1, Ordering::SeqCst);
        (self.before)(n, call);
        if call.kind == K::Clone
            && let Some(watch) = &call.size_watch
        {
            fs::create_dir_all(watch.dir.join(".git")).unwrap();
            fs::write(watch.dir.join("README"), "cloned\n").unwrap();
        }
        let result = self.fake.run(call, cancel, line);
        (self.after)(n, call);
        result
    }
}

// The answers; the kind names the call that gets it.

fn c0() -> Step {
    (K::Version, FakeAnswer::ok("git version 2.45.0\n"))
}
fn c1() -> Step {
    (K::Clone, FakeAnswer::ok(""))
}
fn c2(commit: &str) -> Step {
    (K::HasCommit, FakeAnswer::ok(&format!("{commit}\n")))
}
fn c2_absent() -> Step {
    (K::HasCommit, FakeAnswer::code(1, &[]))
}
fn c3() -> Step {
    (K::FetchTip, FakeAnswer::ok(""))
}
fn c3b() -> Step {
    (K::FetchCommit, FakeAnswer::ok(""))
}
fn c4() -> Step {
    (K::Switch, FakeAnswer::ok(""))
}
fn c5(head: &str, branch: Option<&str>, entries: &str) -> Step {
    let name = branch.unwrap_or("(detached)");
    (
        K::State,
        FakeAnswer::ok(&format!(
            "# branch.oid {head}\0# branch.head {name}\0{entries}"
        )),
    )
}
fn c6(url: &str) -> Step {
    (K::Origin, FakeAnswer::ok(&format!("{url}\0")))
}
fn c7(held_by: &str) -> Step {
    (K::Orphan, FakeAnswer::ok(&format!("{held_by}\n")))
}
fn c8(yes: bool) -> Step {
    (
        K::Ancestor,
        if yes {
            FakeAnswer::ok("")
        } else {
            FakeAnswer::code(1, &[])
        },
    )
}
fn c9(n: u64) -> Step {
    (K::Count, FakeAnswer::ok(&format!("{n}\n")))
}
fn c10() -> Step {
    (K::Shallow, FakeAnswer::ok("false\n"))
}
fn failing(kind: K, code: i32, text: &str) -> Step {
    (kind, FakeAnswer::code(code, &[text]))
}

const DIRTY: &str = "1 .M N... 100644 100644 100644 aaaa bbbb f.txt\0";

/// What `inspect` reads of a clone that has no pin: C6, C5, C7 (detached only), C10.
fn reads_no_pin(head: &str, branch: Option<&str>, entries: &str, held: Option<&str>) -> Vec<Step> {
    let mut steps = vec![c6(ADDRESS), c5(head, branch, entries)];
    steps.extend(held.map(c7));
    steps.push(c10());
    steps
}

/// A clone at its pin.
fn reads_at_pin(head: &str, branch: Option<&str>, entries: &str, held: Option<&str>) -> Vec<Step> {
    let mut steps = vec![c6(ADDRESS), c5(head, branch, entries), c2(head)];
    steps.extend(held.map(c7));
    steps.push(c10());
    steps
}

/// A clone whose HEAD is `by` commits behind its pin.
fn reads_behind(
    head: &str,
    pin: &str,
    branch: Option<&str>,
    entries: &str,
    held: Option<&str>,
) -> Vec<Step> {
    let mut steps = vec![
        c6(ADDRESS),
        c5(head, branch, entries),
        c2(pin),
        c8(false),
        c8(true),
        c9(2),
    ];
    steps.extend(held.map(c7));
    steps.push(c10());
    steps
}

fn joined(parts: Vec<Vec<Step>>) -> Vec<Step> {
    parts.into_iter().flatten().collect()
}

fn bed_with_clone(name: &str, pin: Option<&str>) -> Bed {
    let bed = Bed::new(name, ADDRESS, pin);
    bed.make_clone();
    bed
}

fn head_file(bed: &Bed) -> Vec<u8> {
    fs::read(bed.clone_dir().join(".git/HEAD")).unwrap()
}

// ---------------------------------------------------------------------------------------------
// clone: a new one
// ---------------------------------------------------------------------------------------------

#[test]
fn a_new_clone_without_a_pin_records_the_head_it_cloned_with_one_write() {
    let bed = Bed::new("fresh-nopin", "git@example.org:team/repo.git#v1.0", None);
    let before = bed.snapshot();
    let item_before = bed.hash();
    let runner = Scripted::new(vec![c0(), c1(), c2(H1)]);

    let outcome = bed.run_clone(&runner).unwrap();

    assert_eq!(
        outcome,
        CloneOutcome::Cloned {
            commit: H1.into(),
            pinned: true
        }
    );
    runner.expect(&[K::Version, K::Clone, K::HasCommit]);
    let clone_call = &runner.calls()[1];
    assert!(
        clone_call
            .args_lossy()
            .contains(&"--branch=v1.0".to_string())
    );
    assert!(
        clone_call.size_watch.is_some(),
        "batch mode watches the size"
    );
    assert!(bed.clone_dir().join(".git").is_dir());
    assert!(!bed.new_dir().exists());
    let r = bed.resource();
    assert_eq!(r.git_pin.as_deref(), Some(H1));
    assert_eq!(r.git.as_deref(), Some("git@example.org:team/repo.git"));
    assert_eq!(r.git_ref.as_deref(), Some("v1.0"));
    assert_ne!(bed.hash(), item_before);
    assert_eq!(
        bed.changed_since(&before),
        BTreeSet::from([bed.item_file()]),
        "the write of the pin changed the file of the item and nothing else"
    );
}

#[test]
fn a_new_clone_at_a_pin_switches_the_fresh_clone_and_writes_nothing() {
    let bed = Bed::new("fresh-pin", ADDRESS, Some(H2));
    let before = bed.snapshot();
    let runner = Scripted::new(vec![c0(), c1(), c2(H1), c2(H2), c4()]);

    let outcome = bed.run_clone(&runner).unwrap();

    assert_eq!(
        outcome,
        CloneOutcome::Cloned {
            commit: H2.into(),
            pinned: false
        }
    );
    runner.expect(&[K::Version, K::Clone, K::HasCommit, K::HasCommit, K::Switch]);
    let switch = &runner.calls()[4];
    assert_eq!(
        work_tree(switch),
        bed.new_dir().display().to_string(),
        "a fresh clone is moved in `.new-`, before the rename"
    );
    assert!(bed.clone_dir().join(".git").is_dir() && !bed.new_dir().exists());
    assert!(bed.changed_since(&before).is_empty(), "nothing was written");
}

#[test]
fn a_new_clone_already_at_its_pin_is_not_switched() {
    let bed = Bed::new("fresh-at-pin", ADDRESS, Some(H1));
    let runner = Scripted::new(vec![c0(), c1(), c2(H1), c2(H1)]);
    let outcome = bed.run_clone(&runner).unwrap();
    assert_eq!(
        outcome,
        CloneOutcome::Cloned {
            commit: H1.into(),
            pinned: false
        }
    );
    runner.expect(&[K::Version, K::Clone, K::HasCommit, K::HasCommit]);
}

#[test]
fn a_pin_that_the_clone_lacks_is_fetched_by_id_and_a_pin_the_host_does_not_give_keeps_the_tip() {
    let bed = Bed::new("fresh-fetch", ADDRESS, Some(H2));
    let runner = Scripted::new(vec![c0(), c1(), c2(H1), c2_absent(), c3b(), c2(H2), c4()]);
    let outcome = bed.run_clone(&runner).unwrap();
    assert!(matches!(outcome, CloneOutcome::Cloned { ref commit, .. } if commit == H2));
    runner.expect(&[
        K::Version,
        K::Clone,
        K::HasCommit,
        K::HasCommit,
        K::FetchCommit,
        K::HasCommit,
        K::Switch,
    ]);
    let fetch = &runner.calls()[4];
    assert!(fetch.args_lossy().iter().any(|a| a.contains(H2)));
    assert_eq!(work_tree(fetch), bed.new_dir().display().to_string());

    // The host does not give it, or says yes and does not: the clone is kept at the tip and
    // nothing is written.
    for (name, fetch, rechecked) in [
        (
            "fresh-missing-refused",
            failing(
                K::FetchCommit,
                128,
                "fatal: remote error: upload-pack: not our ref",
            ),
            false,
        ),
        ("fresh-missing-empty", c3b(), true),
    ] {
        let bed = Bed::new(name, ADDRESS, Some(H2));
        let before = bed.snapshot();
        let mut steps = vec![c0(), c1(), c2(H1), c2_absent(), fetch];
        let mut kinds = vec![
            K::Version,
            K::Clone,
            K::HasCommit,
            K::HasCommit,
            K::FetchCommit,
        ];
        if rechecked {
            steps.push(c2_absent());
            kinds.push(K::HasCommit);
        }
        let runner = Scripted::new(steps);
        assert_eq!(bed.run_clone(&runner).unwrap(), CloneOutcome::PinMissing);
        runner.expect(&kinds);
        assert!(
            bed.clone_dir().join(".git").is_dir(),
            "{name}: kept at the tip"
        );
        assert!(!bed.new_dir().exists());
        assert!(bed.changed_since(&before).is_empty());
    }
}

#[test]
fn a_stale_write_leaves_the_clone_and_says_so() {
    let bed = Bed::new("stale-clone", ADDRESS, None);
    let t = bed.target();
    // The item changes while git runs: the target carries the hash of before.
    let patch = RepositoryPatch {
        title: Some(Some("changed meanwhile".into())),
        ..Default::default()
    };
    ops::edit_repository(&bed.store, &bed.item, &bed.rid, patch, bed.seen(), "test").unwrap();
    let before = bed.snapshot();
    let runner = Scripted::new(vec![c0(), c1(), c2(H1)]);

    let result = bed.run_clone_with(&runner, &t, &Cancel::new());

    // The clone exists by now, so this is an answer and not an error: it says what is true.
    assert_eq!(
        result.unwrap(),
        CloneOutcome::NotMoved(
            "the clone is made at 1111111; the item changed while git was running, so the pin \
             was not written; noted repo update pins the tip"
                .into()
        )
    );
    runner.expect(&[K::Version, K::Clone, K::HasCommit]);
    assert!(bed.clone_dir().join(".git").is_dir(), "the clone stays");
    assert!(!bed.new_dir().exists());
    assert!(bed.changed_since(&before).is_empty(), "nothing was written");
    assert_eq!(
        bed.resource().git_pin,
        None,
        "one attempt, no second try with the newer hash: a retry would have written the pin"
    );

    // The way on that the sentence names: `clone` now finds a clone without a pin and says the
    // same thing as for any clone without one.
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_no_pin(H1, Some("main"), "", None),
    ]));
    let CloneOutcome::NotMoved(text) = bed.run_clone(&runner).unwrap() else {
        panic!("a clone without a pin is not moved");
    };
    assert!(text.contains("noted repo update"), "{text}");
}

// ---------------------------------------------------------------------------------------------
// clone: one that exists
// ---------------------------------------------------------------------------------------------

#[test]
fn an_existing_clone_without_a_pin_is_not_changed_and_the_sentence_names_update() {
    let bed = bed_with_clone("exists-nopin", None);
    let before = bed.snapshot();
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_no_pin(H1, Some("main"), "", None),
    ]));
    let outcome = bed.run_clone(&runner).unwrap();
    let CloneOutcome::NotMoved(text) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(text.contains("noted repo update"), "{text}");
    runner.expect(&[K::Version, K::Origin, K::State, K::Shallow]);
    assert!(
        bed.changed_since(&before).is_empty(),
        "R5: no pin is written"
    );
}

#[test]
fn an_existing_clone_at_its_pin_has_nothing_to_do() {
    let bed = bed_with_clone("exists-atpin", Some(H1));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_pin(H1, Some("main"), "", None),
    ]));
    assert_eq!(bed.run_clone(&runner).unwrap(), CloneOutcome::AlreadyAtPin);
    runner.expect(&[K::Version, K::Origin, K::State, K::HasCommit, K::Shallow]);
}

#[test]
fn an_existing_clone_behind_its_pin_moves_when_nothing_is_lost_and_writes_nothing() {
    let bed = bed_with_clone("exists-behind", Some(H2));
    let before = bed.snapshot();
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_behind(H1, H2, Some("main"), "", None),
        vec![c4()],
    ]));
    let outcome = bed.run_clone(&runner).unwrap();
    assert_eq!(outcome, CloneOutcome::Moved { commit: H2.into() });
    runner.expect(&[
        K::Version,
        K::Origin,
        K::State,
        K::HasCommit,
        K::Ancestor,
        K::Ancestor,
        K::Count,
        K::Shallow,
        K::Switch,
    ]);
    assert_eq!(
        work_tree(runner.calls().last().unwrap()),
        bed.clone_dir().display().to_string()
    );
    assert!(bed.changed_since(&before).is_empty());
}

#[test]
fn a_detached_head_that_a_ref_holds_moves_and_one_that_no_ref_holds_does_not() {
    let bed = bed_with_clone("exists-detached-held", Some(H2));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_behind(H1, H2, None, "", Some("refs/heads/topic")),
        vec![c4()],
    ]));
    assert_eq!(
        bed.run_clone(&runner).unwrap(),
        CloneOutcome::Moved { commit: H2.into() }
    );
    assert_eq!(runner.call(K::Orphan).len(), 1);

    let bed = bed_with_clone("exists-detached-lost", Some(H2));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_behind(H1, H2, None, "", Some("")),
    ]));
    assert_eq!(
        bed.run_clone(&runner).unwrap(),
        CloneOutcome::NotMoved(
            "the clone has tracked changes (or commits on no branch); nothing was moved".into()
        )
    );
    assert!(runner.call(K::Switch).is_empty(), "C4 did not run");
    assert_eq!(head_file(&bed), b"ref: refs/heads/main\n");
}

#[test]
fn tracked_changes_keep_the_clone_where_it_is_and_run_no_move() {
    let bed = bed_with_clone("exists-dirty", Some(H2));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_behind(H1, H2, Some("main"), DIRTY, None),
    ]));
    assert_eq!(
        bed.run_clone(&runner).unwrap(),
        CloneOutcome::NotMoved(
            "the clone has tracked changes (or commits on no branch); nothing was moved".into()
        )
    );
    assert!(runner.call(K::Switch).is_empty());
    runner.audited();
}

#[test]
fn an_operation_in_progress_is_named_by_its_flag_and_no_move_runs() {
    for (name, operation, noun) in [
        ("BISECT_LOG", Operation::Bisect, "a bisect"),
        ("MERGE_HEAD", Operation::Merge, "a merge"),
        ("REVERT_HEAD", Operation::Revert, "a revert"),
        ("CHERRY_PICK_HEAD", Operation::CherryPick, "a cherry-pick"),
        ("rebase-merge", Operation::Rebase, "a rebase"),
        ("rebase-apply", Operation::Rebase, "a rebase"),
    ] {
        let bed = bed_with_clone(&format!("exists-op-{name}"), Some(H2));
        fs::write(bed.clone_dir().join(".git").join(name), "").unwrap();
        let runner = Scripted::new(joined(vec![
            vec![c0()],
            reads_behind(H1, H2, Some("main"), "", None),
        ]));
        let state = {
            let t = bed.target();
            let probe = Scripted::new(reads_behind(H1, H2, Some("main"), "", None));
            inspect(&probe, bed.store.dir(), &t, &Cancel::new()).unwrap()
        };
        assert!(
            matches!(state, CloneState::Behind { by: 2, flags } if flags.operation == Some(operation)),
            "{name}: {state:?}"
        );
        assert_eq!(
            bed.run_clone(&runner).unwrap(),
            CloneOutcome::NotMoved(format!(
                "{noun} is in progress in the clone; finish or abort it first; nothing was moved"
            )),
            "{name}"
        );
        assert!(runner.call(K::Switch).is_empty(), "{name}: C4 ran");
        assert_eq!(head_file(&bed), b"ref: refs/heads/main\n");
    }
}

#[test]
fn a_move_that_git_refuses_is_nothing_moved_with_the_first_line_of_git() {
    for code in [1, 128] {
        let bed = bed_with_clone(&format!("exists-refused-{code}"), Some(H2));
        let before = bed.snapshot();
        let runner = Scripted::new(joined(vec![
            vec![c0()],
            reads_behind(H1, H2, Some("main"), "", None),
            vec![failing(
                K::Switch,
                code,
                "error: The following untracked working tree files would be overwritten by checkout:",
            )],
        ]));
        let outcome = bed.run_clone(&runner).unwrap();
        assert_eq!(
            outcome,
            CloneOutcome::NotMoved(
                "nothing was moved: git said error: The following untracked working tree files \
                 would be overwritten by checkout:"
                    .into()
            )
        );
        assert_eq!(runner.call(K::Switch).len(), 1, "C4 is never retried");
        assert!(bed.changed_since(&before).is_empty(), "R5: nothing written");
    }
    // Any other exit code is an error, not a refusal.
    let bed = bed_with_clone("exists-refused-2", Some(H2));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_behind(H1, H2, Some("main"), "", None),
        vec![failing(K::Switch, 2, "boom")],
    ]));
    assert!(matches!(bed.run_clone(&runner), Err(GitFailure::Git(_))));
}

#[test]
fn a_clone_ahead_or_diverged_from_its_pin_moves_under_the_same_rule() {
    let bed = bed_with_clone("exists-ahead", Some(H2));
    let runner = Scripted::new(vec![
        c0(),
        c6(ADDRESS),
        c5(H3, Some("main"), ""),
        c2(H2),
        c8(true),
        c9(1),
        c10(),
        c4(),
    ]);
    assert_eq!(
        bed.run_clone(&runner).unwrap(),
        CloneOutcome::Moved { commit: H2.into() }
    );

    let bed = bed_with_clone("exists-diverged", Some(H2));
    let runner = Scripted::new(vec![
        c0(),
        c6(ADDRESS),
        c5(H3, Some("main"), ""),
        c2(H2),
        c8(false),
        c8(false),
        c10(),
        c4(),
    ]);
    assert_eq!(
        bed.run_clone(&runner).unwrap(),
        CloneOutcome::Moved { commit: H2.into() }
    );
}

#[test]
fn a_pin_missing_from_an_existing_clone_is_fetched_with_c3_then_c3b_and_the_state_is_read_again() {
    // C3 brings it: no C3b.
    let bed = bed_with_clone("exists-missing-c3", Some(H2));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        vec![c6(ADDRESS), c5(H1, Some("main"), ""), c2_absent(), c10()],
        vec![c2_absent(), c3(), c2(H2)],
        reads_behind(H1, H2, Some("main"), "", None),
        vec![c4()],
    ]));
    assert_eq!(
        bed.run_clone(&runner).unwrap(),
        CloneOutcome::Moved { commit: H2.into() }
    );
    assert!(runner.call(K::FetchCommit).is_empty());
    assert_eq!(runner.call(K::FetchTip).len(), 1);

    // C3 does not, C3b does.
    let bed = bed_with_clone("exists-missing-c3b", Some(H2));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        vec![c6(ADDRESS), c5(H1, Some("main"), ""), c2_absent(), c10()],
        vec![c2_absent(), c3(), c2_absent(), c3b(), c2(H2)],
        reads_behind(H1, H2, Some("main"), "", None),
        vec![c4()],
    ]));
    assert_eq!(
        bed.run_clone(&runner).unwrap(),
        CloneOutcome::Moved { commit: H2.into() }
    );
    runner.audited();

    // Neither does: `PinMissing`, the clone is as it was.
    let bed = bed_with_clone("exists-missing-none", Some(H2));
    let before = bed.snapshot();
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        vec![c6(ADDRESS), c5(H1, Some("main"), ""), c2_absent(), c10()],
        vec![
            c2_absent(),
            c3(),
            c2_absent(),
            failing(K::FetchCommit, 128, "fatal: not our ref"),
        ],
    ]));
    assert_eq!(bed.run_clone(&runner).unwrap(), CloneOutcome::PinMissing);
    assert!(runner.call(K::Switch).is_empty());
    assert_eq!(head_file(&bed), b"ref: refs/heads/main\n");
    assert!(bed.changed_since(&before).is_empty());
}

// ---------------------------------------------------------------------------------------------
// update
// ---------------------------------------------------------------------------------------------

fn reads_at_h1() -> Vec<Step> {
    reads_at_pin(H1, Some("main"), "", None)
}

#[test]
fn update_pins_the_tip_with_one_write_and_moves_a_clean_clone() {
    let bed = bed_with_clone("update-moves", Some(H1));
    let before = bed.snapshot();
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_h1(),
        vec![c3(), c2(H2)],
        vec![c5(H1, Some("main"), ""), c4()],
    ]));

    let outcome = bed.run_update(&runner).unwrap();

    assert_eq!(
        outcome,
        UpdateOutcome::Pinned {
            commit: H2.into(),
            moved: true
        }
    );
    runner.expect(&[
        K::Version,
        K::Origin,
        K::State,
        K::HasCommit,
        K::Shallow,
        K::FetchTip,
        K::HasCommit,
        K::State,
        K::Switch,
    ]);
    let fetch = &runner.calls()[5];
    assert!(
        fetch
            .args_lossy()
            .contains(&"+HEAD:refs/noted/tip".to_string()),
        "no stored reference: the default branch"
    );
    assert_eq!(
        runner.calls()[6].args_lossy().last().unwrap(),
        "refs/noted/tip^{commit}"
    );
    assert_eq!(bed.resource().git_pin.as_deref(), Some(H2));
    assert_eq!(
        bed.changed_since(&before),
        BTreeSet::from([bed.item_file()])
    );
}

#[test]
fn update_with_tracked_changes_pins_and_does_not_move() {
    let bed = bed_with_clone("update-dirty", Some(H1));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_pin(H1, Some("main"), DIRTY, None),
        vec![c3(), c2(H2)],
        vec![c5(H1, Some("main"), DIRTY)],
    ]));
    assert_eq!(
        bed.run_update(&runner).unwrap(),
        UpdateOutcome::PinnedNotMoved {
            commit: H2.into(),
            why: "tracked changes".into()
        }
    );
    assert_eq!(
        bed.resource().git_pin.as_deref(),
        Some(H2),
        "the pin stays written"
    );
    assert!(runner.call(K::Switch).is_empty());
    assert_eq!(head_file(&bed), b"ref: refs/heads/main\n");
}

#[test]
fn update_in_an_operation_pins_and_names_the_operation_without_a_move() {
    let bed = bed_with_clone("update-bisect", Some(H1));
    fs::write(bed.clone_dir().join(".git/BISECT_LOG"), "").unwrap();
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_h1(),
        vec![c3(), c2(H2)],
        vec![c5(H1, Some("main"), "")],
    ]));
    assert_eq!(
        bed.run_update(&runner).unwrap(),
        UpdateOutcome::PinnedNotMoved {
            commit: H2.into(),
            why: "a bisect is in progress".into()
        }
    );
    assert!(runner.call(K::Switch).is_empty());
}

#[test]
fn update_on_a_detached_head_that_no_ref_holds_pins_and_does_not_move() {
    let bed = bed_with_clone("update-detached", Some(H1));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_pin(H1, None, "", Some("")),
        vec![c3(), c2(H2)],
        vec![c5(H1, None, "")],
    ]));
    let outcome = bed.run_update(&runner).unwrap();
    assert!(
        matches!(&outcome, UpdateOutcome::PinnedNotMoved { commit, why } if commit == H2 && why.contains("no branch or tag")),
        "{outcome:?}"
    );
    assert_eq!(
        runner.call(K::Orphan).len(),
        1,
        "C7 is asked once, before the fetch, and its answer is kept"
    );
    assert!(runner.call(K::Switch).is_empty());
}

#[test]
fn update_asks_c7_before_the_fetch_and_keeps_the_answer_for_a_head_that_the_fetch_unheld() {
    // The answer of C7 was "refs/noted/tip" before the fetch; the fetch forces that ref away.
    // The move uses the answer taken before it.
    let bed = bed_with_clone("update-c7-first", Some(H1));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_pin(H1, None, "", Some("refs/noted/tip")),
        vec![c3(), c2(H2)],
        vec![c5(H1, None, ""), c4()],
    ]));
    assert_eq!(
        bed.run_update(&runner).unwrap(),
        UpdateOutcome::Pinned {
            commit: H2.into(),
            moved: true
        }
    );
    let kinds = runner.fake.kinds();
    let c7_at = kinds.iter().position(|k| *k == K::Orphan).unwrap();
    let c3_at = kinds.iter().position(|k| *k == K::FetchTip).unwrap();
    assert!(c7_at < c3_at, "{kinds:?}");
    assert_eq!(kinds.iter().filter(|k| **k == K::Orphan).count(), 1);
}

#[test]
fn update_when_git_refuses_the_move_keeps_the_pin_and_says_what_git_said() {
    let bed = bed_with_clone("update-refused", Some(H1));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_h1(),
        vec![c3(), c2(H2)],
        vec![
            c5(H1, Some("main"), ""),
            failing(
                K::Switch,
                128,
                "error: Your local changes to f.txt would be overwritten",
            ),
        ],
    ]));
    assert_eq!(
        bed.run_update(&runner).unwrap(),
        UpdateOutcome::PinnedNotMoved {
            commit: H2.into(),
            why: "git said: error: Your local changes to f.txt would be overwritten".into()
        }
    );
    assert_eq!(bed.resource().git_pin.as_deref(), Some(H2));
}

#[test]
fn update_does_not_move_a_clone_whose_head_is_not_where_it_was_when_the_fetch_began() {
    // The fetch may take minutes. C5 after it shows another commit, or the same commit on no
    // branch: the pin is written (it is what the host has), no move is run, and the sentence says
    // that the clone changed.
    for (name, now, entries) in [
        (
            "update-head-moved",
            c5(H3, Some("main"), ""),
            vec![] as Vec<Step>,
        ),
        (
            "update-head-detached",
            c5(H1, None, ""),
            vec![c7("refs/heads/main")],
        ),
    ] {
        let bed = bed_with_clone(name, Some(H1));
        let before = bed.snapshot();
        let runner = Scripted::new(joined(vec![
            vec![c0()],
            reads_at_h1(),
            vec![c3(), c2(H2)],
            vec![now],
            entries,
        ]));

        let outcome = bed.run_update(&runner).unwrap();

        assert_eq!(
            outcome,
            UpdateOutcome::PinnedNotMoved {
                commit: H2.into(),
                why: "the clone changed while git was running".into()
            },
            "{name}"
        );
        assert!(runner.call(K::Switch).is_empty(), "{name}: no C4");
        assert_eq!(bed.resource().git_pin.as_deref(), Some(H2), "{name}");
        assert_eq!(
            bed.changed_since(&before),
            BTreeSet::from([bed.item_file()]),
            "{name}: the pin is written once and nothing else"
        );
        assert_eq!(head_file(&bed), b"ref: refs/heads/main\n", "{name}");
    }
}

#[test]
fn update_when_the_pin_is_the_tip_writes_nothing_and_does_not_move() {
    let bed = bed_with_clone("update-same", Some(H2));
    let before = bed.snapshot();
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_behind(H1, H2, Some("main"), "", None),
        vec![c3(), c2(H2)],
    ]));
    assert_eq!(bed.run_update(&runner).unwrap(), UpdateOutcome::AlreadyTip);
    assert!(runner.call(K::Switch).is_empty());
    assert!(bed.changed_since(&before).is_empty());
}

#[test]
fn update_follows_a_branch_then_a_tag_and_only_when_the_branch_is_missing() {
    let bed = bed_with_clone("update-tag", Some(H1));
    let edit = RepositoryPatch {
        git_ref: Some(Some("v1.0".into())),
        ..Default::default()
    };
    ops::edit_repository(&bed.store, &bed.item, &bed.rid, edit, bed.seen(), "test").unwrap();
    assert_eq!(
        bed.resource().git_pin,
        None,
        "a new reference clears the pin"
    );
    bed.set_pin(Some(H1));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_h1(),
        vec![
            failing(
                K::FetchTip,
                128,
                "fatal: couldn't find remote ref refs/heads/v1.0",
            ),
            c3(),
            c2(H2),
        ],
        vec![c5(H1, Some("main"), ""), c4()],
    ]));
    let outcome = bed.run_update(&runner).unwrap();
    assert!(matches!(outcome, UpdateOutcome::Pinned { moved: true, .. }));
    let fetches = runner.call(K::FetchTip);
    assert_eq!(fetches.len(), 2);
    assert!(
        fetches[0]
            .args_lossy()
            .contains(&"+refs/heads/v1.0:refs/noted/tip".to_string())
    );
    assert!(
        fetches[1]
            .args_lossy()
            .contains(&"+refs/tags/v1.0:refs/noted/tip".to_string())
    );

    // Another failure is not a missing branch: no tag is tried, the pin stays.
    let bed = bed_with_clone("update-host-down", Some(H1));
    let before = bed.snapshot();
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_h1(),
        vec![failing(
            K::FetchTip,
            128,
            "fatal: unable to access: Could not resolve host: example.org",
        )],
    ]));
    let error = bed.run_update(&runner).unwrap_err();
    assert!(matches!(error, GitFailure::Git(_)), "{error:?}");
    assert_eq!(runner.call(K::FetchTip).len(), 1);
    assert!(bed.changed_since(&before).is_empty());
    assert_eq!(head_file(&bed), b"ref: refs/heads/main\n");
}

#[test]
fn update_to_a_commit_pins_what_the_clone_has_or_fetches_it_and_is_refused_without_a_clone() {
    // The clone has it: no network call at all.
    let bed = bed_with_clone("update-to-have", Some(H1));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_h1(),
        vec![c2(H3)],
        vec![c5(H1, Some("main"), ""), c4()],
    ]));
    let t = bed.target();
    let outcome = bed
        .run_update_with(&runner, &t, Some(H3), &Cancel::new())
        .unwrap();
    assert_eq!(
        outcome,
        UpdateOutcome::Pinned {
            commit: H3.into(),
            moved: true
        }
    );
    assert!(runner.call(K::FetchTip).is_empty() && runner.call(K::FetchCommit).is_empty());

    // It has not: C3, then C3b into `refs/noted/pin`.
    let bed = bed_with_clone("update-to-fetch", Some(H1));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_h1(),
        vec![c2_absent(), c3(), c2_absent(), c3b(), c2(H3)],
        vec![c5(H1, Some("main"), ""), c4()],
    ]));
    let t = bed.target();
    bed.run_update_with(&runner, &t, Some(H3), &Cancel::new())
        .unwrap();
    assert_eq!(bed.resource().git_pin.as_deref(), Some(H3));
    assert!(
        runner.call(K::FetchCommit)[0]
            .args_lossy()
            .contains(&format!("+{H3}:refs/noted/pin"))
    );

    // No host gives it: an error, the pin stays.
    let bed = bed_with_clone("update-to-none", Some(H1));
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_h1(),
        vec![
            c2_absent(),
            c3(),
            c2_absent(),
            failing(K::FetchCommit, 128, "fatal: not our ref"),
        ],
    ]));
    let t = bed.target();
    let error = bed
        .run_update_with(&runner, &t, Some(H3), &Cancel::new())
        .unwrap_err();
    assert!(error.to_string().contains("not in the clone"), "{error}");
    assert_eq!(bed.resource().git_pin.as_deref(), Some(H1));

    // Without a clone it is refused, and nothing but C0 ran.
    let bed = Bed::new("update-to-noclone", ADDRESS, Some(H1));
    let runner = Scripted::new(vec![c0()]);
    let t = bed.target();
    let error = bed
        .run_update_with(&runner, &t, Some(H3), &Cancel::new())
        .unwrap_err();
    assert!(matches!(error, GitFailure::NotAllowed(_)), "{error:?}");
    assert!(error.to_string().contains("noted repo clone"));
    runner.expect(&[K::Version]);

    // A name is not a commit.
    let bed = bed_with_clone("update-to-name", Some(H1));
    let runner = Scripted::new(vec![c0()]);
    let t = bed.target();
    for name in [
        "main",
        "HEAD",
        "4f0b6a5",
        "--upload-pack=x",
        &"A".repeat(40),
    ] {
        let error = bed
            .run_update_with(&runner, &t, Some(name), &Cancel::new())
            .unwrap_err();
        assert!(
            matches!(error, GitFailure::BadValue(_)),
            "{name}: {error:?}"
        );
        runner.fake.push(c0().1.expecting(K::Version));
    }
}

#[test]
fn a_stale_update_writes_nothing_moves_nothing_and_keeps_the_fetched_objects() {
    let bed = bed_with_clone("update-stale", Some(H1));
    let t = bed.target();
    let patch = RepositoryPatch {
        title: Some(Some("changed meanwhile".into())),
        ..Default::default()
    };
    ops::edit_repository(&bed.store, &bed.item, &bed.rid, patch, bed.seen(), "test").unwrap();
    let before = bed.snapshot();
    let runner = Scripted::new(joined(vec![vec![c0()], reads_at_h1(), vec![c3(), c2(H2)]]));
    let result = bed.run_update_with(&runner, &t, None, &Cancel::new());
    assert!(matches!(result, Err(GitFailure::Stale)), "{result:?}");
    assert!(
        runner.call(K::Switch).is_empty(),
        "no move after a stale write"
    );
    assert!(bed.changed_since(&before).is_empty());
    assert_eq!(head_file(&bed), b"ref: refs/heads/main\n");
}

#[test]
fn update_stops_on_a_clone_that_is_missing_broken_or_elsewhere() {
    let bed = Bed::new("update-noclone", ADDRESS, Some(H1));
    let runner = Scripted::new(vec![c0()]);
    assert!(matches!(
        bed.run_update(&runner),
        Err(GitFailure::NotAllowed(_))
    ));
    runner.expect(&[K::Version]);

    // A directory that is not a repository.
    let bed = Bed::new("update-broken", ADDRESS, Some(H1));
    fs::create_dir_all(bed.clone_dir()).unwrap();
    let runner = Scripted::new(vec![c0()]);
    let error = bed.run_update(&runner).unwrap_err();
    assert!(matches!(error, GitFailure::NotAllowed(_)), "{error:?}");
    assert!(error.to_string().contains("move it away"));
    runner.expect(&[K::Version]);

    // The origin is not the address: both ways out are quoted, nothing moves.
    let bed = bed_with_clone("update-elsewhere", Some(H1));
    let before = bed.snapshot();
    let runner = Scripted::new(vec![c0(), c6("https://example.org/team/other.git")]);
    let error = bed.run_update(&runner).unwrap_err();
    let text = error.to_string();
    assert!(matches!(error, GitFailure::NotAllowed(_)), "{text}");
    let dir = bed.clone_dir().display().to_string();
    assert!(text.contains("noted repo clone"), "{text}");
    assert!(
        text.contains(&format!("git -C '{dir}' remote set-url origin '{ADDRESS}'")),
        "{text}"
    );
    runner.expect(&[K::Version, K::Origin]);
    assert!(bed.changed_since(&before).is_empty());
    assert_eq!(head_file(&bed), b"ref: refs/heads/main\n");
}

// ---------------------------------------------------------------------------------------------
// The checks, the version, every call that fails, the lock
// ---------------------------------------------------------------------------------------------

#[test]
fn a_stored_value_that_fails_its_check_is_never_given_to_git() {
    let bed = Bed::new("bad-values", ADDRESS, Some(H1));
    let good = bed.target();
    for (label, t, word) in [
        (
            "address",
            Target {
                address: "file:///etc/passwd".into(),
                ..good.clone()
            },
            "this address fails its check",
        ),
        (
            "address with an option",
            Target {
                address: "--upload-pack=x".into(),
                ..good.clone()
            },
            "this address fails its check",
        ),
        (
            "reference",
            Target {
                git_ref: Some("--upload-pack=x".into()),
                ..good.clone()
            },
            "this reference fails its check",
        ),
        (
            "pin",
            Target {
                pin: Some("NOT HEX".into()),
                ..good.clone()
            },
            "this pin fails its check",
        ),
    ] {
        let runner = Scripted::new(vec![c0()]);
        let error = bed.run_clone_with(&runner, &t, &Cancel::new()).unwrap_err();
        assert!(
            matches!(&error, GitFailure::BadValue(text) if text.starts_with(word)),
            "{label}: {error:?}"
        );
        runner.expect(&[K::Version]);
        let runner = Scripted::new(vec![c0()]);
        let error = bed
            .run_update_with(&runner, &t, None, &Cancel::new())
            .unwrap_err();
        assert!(
            matches!(&error, GitFailure::BadValue(text) if text.starts_with(word)),
            "{label}: {error:?}"
        );
        runner.expect(&[K::Version]);
    }
    assert!(!bed.new_dir().exists() && !bed.clone_dir().exists());
}

#[test]
fn a_git_that_is_missing_or_too_old_stops_before_anything_else() {
    let bed = Bed::new("old-git", ADDRESS, None);
    let before = bed.snapshot();
    for answer in [
        FakeAnswer::ok("git version 2.29.1\n"),
        FakeAnswer::error(GitError::Spawn("No such file or directory".into())),
    ] {
        let runner = Scripted::new(vec![(K::Version, answer)]);
        let error = bed.run_clone(&runner).unwrap_err();
        eprintln!("old or missing git: {error}");
        assert!(!error.to_string().is_empty());
        runner.expect(&[K::Version]);
        let runner = Scripted::new(vec![(K::Version, FakeAnswer::ok("git version 2.29.1\n"))]);
        assert!(bed.run_update(&runner).is_err());
        runner.expect(&[K::Version]);
    }
    assert!(
        !bed.calls().lock_path().exists(),
        "no lock before C0 passed"
    );
    assert!(bed.changed_since(&before).is_empty());
}

#[test]
fn every_call_of_a_new_clone_that_fails_stops_the_action_with_its_sentence_and_removes_new() {
    // The calls of a clone at a pin that the clone lacks: C1, C2, C2, C3b, C2, C4. C3b is the one
    // call that may fail without stopping: the pin is then looked for once more.
    let calls = || vec![c1(), c2(H1), c2_absent(), c3b(), c2(H2), c4()];
    for stop_at in [0usize, 1, 2, 4, 5] {
        let bed = Bed::new(&format!("fail-{stop_at}"), ADDRESS, Some(H2));
        let before = bed.snapshot();
        let mut script = vec![c0()];
        script.extend(calls().into_iter().take(stop_at));
        script.push(failing(calls()[stop_at].0, 128, "fatal: boom"));
        let runner = Scripted::new(script);
        let error = bed.run_clone(&runner).unwrap_err();
        let text = error.to_string();
        assert!(matches!(error, GitFailure::Git(_)), "{stop_at}: {error:?}");
        assert!(
            text.contains("boom") && !text.contains('\n'),
            "{stop_at}: {text}"
        );
        assert_eq!(
            runner.fake.kinds().len(),
            stop_at + 2,
            "{stop_at}: nothing runs after the failure"
        );
        assert!(!bed.new_dir().exists(), "{stop_at}: `.new-` is removed");
        assert!(!bed.clone_dir().exists(), "{stop_at}: no clone");
        assert!(
            bed.changed_since(&before).is_empty(),
            "{stop_at}: nothing written"
        );
        runner.audited();
    }
}

#[test]
fn a_call_that_the_runner_could_not_finish_has_its_own_sentence_and_leaves_no_new() {
    for (error, word) in [
        (
            GitError::TimedOut(std::time::Duration::from_secs(1)),
            "longer than",
        ),
        (GitError::TooBig(4096), "4 KiB"),
        (GitError::Stopped, "stopped"),
    ] {
        let bed = Bed::new("runner-error", ADDRESS, None);
        let runner = Scripted::new(vec![c0(), (K::Clone, FakeAnswer::error(error))]);
        let failure = bed.run_clone(&runner).unwrap_err();
        assert!(failure.to_string().contains(word), "{failure}");
        assert!(!bed.new_dir().exists() && !bed.clone_dir().exists());
        assert_eq!(bed.resource().git_pin, None);
    }
}

#[test]
fn a_clone_holds_the_lock_and_a_second_action_on_it_is_busy() {
    let bed = Bed::new("lock", ADDRESS, None);
    let calls = bed.calls();
    fs::create_dir_all(calls.repos_dir()).unwrap();
    assert_eq!(
        calls.lock_path().file_name().unwrap().to_string_lossy(),
        format!(".lock-{}-{}", bed.item, bed.rid)
    );
    let hold = || {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(calls.lock_path())
            .unwrap();
        flock(&file, FlockOperation::NonBlockingLockExclusive).unwrap();
        file
    };
    let before = bed.snapshot();
    {
        let _held = hold();
        // `clone` and `update`: C0 first (it is a check of the machine), then the lock.
        let runner = Scripted::new(vec![c0()]);
        let error = bed.run_clone(&runner).unwrap_err();
        assert!(matches!(error, GitFailure::Busy), "{error:?}");
        assert_eq!(
            error.to_string(),
            "another noted process is working on this clone"
        );
        runner.expect(&[K::Version]);
        let runner = Scripted::new(vec![c0()]);
        assert!(matches!(bed.run_update(&runner), Err(GitFailure::Busy)));
        runner.expect(&[K::Version]);

        // Another resource has another lock.
        let other = Calls::new(bed.store.dir(), &bed.item, "other1", Mode::Batch).unwrap();
        assert_ne!(other.lock_path(), calls.lock_path());
    }
    assert!(bed.changed_since(&before).is_empty());
    assert!(!bed.new_dir().exists() && !bed.clone_dir().exists());

    // The lock is gone with the action that held it, whether it succeeded or failed.
    let runner = Scripted::new(vec![c0(), failing(K::Clone, 128, "fatal: boom")]);
    assert!(bed.run_clone(&runner).is_err());
    drop(hold());
    let runner = Scripted::new(vec![c0(), c1(), c2(H1)]);
    assert!(bed.run_clone(&runner).is_ok());
    drop(hold());
}

fn lock_is_free(path: &Path) -> bool {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .unwrap();
    flock(&file, FlockOperation::NonBlockingLockExclusive).is_ok()
}

fn sleeper() -> Child {
    Command::new("sleep")
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn end(mut child: Child) {
    child.kill().unwrap();
    child.wait().unwrap();
}

/// A child that is started while the lock is held, the way `RealGit` starts `git` (`std`'s
/// `Command`), keeps a descriptor of the lock file open for as long as it lives if the descriptor
/// is inherited; and `flock(2)` locks belong to the open file description, so the lock then stays
/// taken after the action has dropped its own descriptor.
#[test]
fn the_lock_is_not_inherited_by_a_child_that_starts_while_it_is_held() {
    // The control: a descriptor that is not close-on-exec is inherited, and the probe sees it.
    let bed = Bed::new("lock-cloexec", ADDRESS, None);
    let control = bed.root.join("control.lock");
    let fd = rustix::fs::open(
        &control,
        OFlags::RDWR | OFlags::CREATE,
        FileMode::RUSR | FileMode::WUSR,
    )
    .unwrap();
    flock(&fd, FlockOperation::NonBlockingLockExclusive).unwrap();
    let child = sleeper();
    drop(fd);
    assert!(
        !lock_is_free(&control),
        "the control: the child inherited the descriptor, so the lock outlives its owner"
    );
    end(child);
    // `wait` can return before the kernel has released the descriptors of the child (seen on
    // Darwin, up to about a millisecond), so this one check waits for it. Nothing else here retries.
    let freed = Instant::now();
    while !lock_is_free(&control) {
        assert!(
            freed.elapsed() < Duration::from_secs(5),
            "the control: the lock goes with the child"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    // The action: a child starts during C1, while the action holds its lock.
    let children: Arc<Mutex<Vec<Child>>> = Arc::default();
    let hold = Arc::clone(&children);
    let runner = Scripted::new(vec![c0(), c1(), c2(H1)]).before(move |_, call| {
        if call.kind == K::Clone {
            hold.lock().unwrap().push(sleeper());
        }
    });
    let result = bed.run_clone(&runner);
    let free = lock_is_free(&bed.calls().lock_path());
    let started: Vec<Child> = children.lock().unwrap().drain(..).collect();
    assert_eq!(
        started.len(),
        1,
        "the child was started while the lock was held"
    );
    started.into_iter().for_each(end);
    result.unwrap();
    assert!(
        free,
        "a child that was started under the lock holds it after the action is done"
    );
}

#[test]
fn inspect_takes_no_lock_and_no_version_check() {
    let bed = bed_with_clone("inspect-lock", Some(H1));
    let calls = bed.calls();
    fs::create_dir_all(calls.repos_dir()).unwrap();
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(calls.lock_path())
        .unwrap();
    flock(&file, FlockOperation::NonBlockingLockExclusive).unwrap();
    let runner = Scripted::new(reads_at_pin(H1, Some("main"), "", None));
    let state = inspect(&runner, bed.store.dir(), &bed.target(), &Cancel::new()).unwrap();
    assert!(matches!(state, CloneState::AtPin { .. }), "{state:?}");
    assert!(!runner.fake.kinds().contains(&K::Version));
}

// ---------------------------------------------------------------------------------------------
// Cancel
// ---------------------------------------------------------------------------------------------

#[test]
fn a_cancel_during_a_new_clone_leaves_no_clone_no_new_and_no_pin() {
    // The calls: C0, C1, C2 (HEAD), C2 (pin), C4. The token is set before each of C1 to C4.
    for at in 1..5 {
        let bed = Bed::new(&format!("cancel-{at}"), ADDRESS, Some(H2));
        let before = bed.snapshot();
        let cancel = Cancel::new();
        let set = cancel.clone();
        let runner = Scripted::new(vec![c0(), c1(), c2(H1), c2(H2), c4()]).before(move |n, _| {
            if n == at {
                set.cancel();
            }
        });
        let result = bed.run_clone_with(&runner, &bed.target(), &cancel);
        assert!(
            matches!(result, Err(GitFailure::Stopped)),
            "{at}: {result:?}"
        );
        assert!(!bed.new_dir().exists(), "{at}: `.new-` removed");
        assert!(!bed.clone_dir().exists(), "{at}: no clone");
        assert!(bed.changed_since(&before).is_empty(), "{at}: no write");
    }
}

#[test]
fn a_cancel_after_the_last_call_is_too_late_and_the_clone_is_complete_and_pinned() {
    let bed = Bed::new("cancel-late", ADDRESS, None);
    let cancel = Cancel::new();
    let set = cancel.clone();
    let runner = Scripted::new(vec![c0(), c1(), c2(H1)]).after(move |n, _| {
        if n == 2 {
            set.cancel();
        }
    });
    let outcome = bed.run_clone_with(&runner, &bed.target(), &cancel).unwrap();
    assert_eq!(
        outcome,
        CloneOutcome::Cloned {
            commit: H1.into(),
            pinned: true
        }
    );
    assert!(bed.clone_dir().join(".git").is_dir());
    assert_eq!(bed.resource().git_pin.as_deref(), Some(H1));
}

#[test]
fn a_cancel_of_update_before_the_pin_is_written_changes_nothing_and_after_it_is_pinned_not_moved() {
    let bed = bed_with_clone("cancel-update-fetch", Some(H1));
    let before = bed.snapshot();
    let cancel = Cancel::new();
    let set = cancel.clone();
    let runner = Scripted::new(joined(vec![vec![c0()], reads_at_h1(), vec![c3()]])).before(
        move |_, call| {
            if call.kind == K::FetchTip {
                set.cancel();
            }
        },
    );
    let result = bed.run_update_with(&runner, &bed.target(), None, &cancel);
    assert!(matches!(result, Err(GitFailure::Stopped)), "{result:?}");
    assert!(bed.changed_since(&before).is_empty());
    assert_eq!(head_file(&bed), b"ref: refs/heads/main\n");

    // After the write the pin is the truth: the move that cancel stopped is reported as such.
    let bed = bed_with_clone("cancel-update-move", Some(H1));
    let cancel = Cancel::new();
    let set = cancel.clone();
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_at_h1(),
        vec![c3(), c2(H2)],
        vec![c5(H1, Some("main"), ""), c4()],
    ]))
    .before(move |_, call| {
        if call.kind == K::Switch {
            set.cancel();
        }
    });
    let outcome = bed
        .run_update_with(&runner, &bed.target(), None, &cancel)
        .unwrap();
    assert_eq!(
        outcome,
        UpdateOutcome::PinnedNotMoved {
            commit: H2.into(),
            why: "stopped".into()
        }
    );
    assert_eq!(bed.resource().git_pin.as_deref(), Some(H2));
}

// ---------------------------------------------------------------------------------------------
// The one deletion
// ---------------------------------------------------------------------------------------------

#[test]
fn a_new_left_by_a_crash_is_removed_by_the_next_clone_of_the_same_resource_only() {
    let bed = Bed::new("stale-new", ADDRESS, None);
    fs::create_dir_all(bed.new_dir().join("deep")).unwrap();
    fs::write(bed.new_dir().join("deep/partial.pack"), "partial").unwrap();
    // A sibling `.new-` of another resource, and a clone of another resource.
    let repos = bed.calls().repos_dir().to_path_buf();
    let sibling = repos.join(format!(".new-{}-other1", bed.item));
    let other_clone = repos.join(format!("{}-other1", bed.item));
    for dir in [&sibling, &other_clone] {
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join("keep.txt"), "keep").unwrap();
    }
    let gone = bed.new_dir().join("deep/partial.pack");
    let runner = Scripted::new(vec![c0(), c1(), c2(H1)]).before(move |_, call| {
        if call.kind == K::Clone {
            assert!(!gone.exists(), "the old `.new-` was removed before C1");
        }
    });
    bed.run_clone(&runner).unwrap();
    for dir in [&sibling, &other_clone] {
        assert_eq!(fs::read(dir.join("keep.txt")).unwrap(), b"keep");
    }
    assert!(!bed.new_dir().exists());
    assert!(bed.clone_dir().join(".git").is_dir());
}

#[test]
fn a_link_or_a_file_at_the_name_of_new_is_neither_followed_nor_removed() {
    let bed = Bed::new("link-new", ADDRESS, None);
    let victim = bed.root.join("victim");
    fs::create_dir_all(&victim).unwrap();
    fs::write(victim.join("precious.txt"), "precious").unwrap();
    fs::create_dir_all(bed.calls().repos_dir()).unwrap();
    symlink(&victim, bed.new_dir()).unwrap();
    let runner = Scripted::new(vec![c0()]);
    let error = bed.run_clone(&runner).unwrap_err();
    assert!(matches!(error, GitFailure::NotAllowed(_)), "{error:?}");
    runner.expect(&[K::Version]);
    assert_eq!(fs::read(victim.join("precious.txt")).unwrap(), b"precious");
    assert!(
        fs::symlink_metadata(bed.new_dir())
            .unwrap()
            .file_type()
            .is_symlink(),
        "the link is still a link"
    );

    // A file at that name: not ours either.
    fs::remove_file(bed.new_dir()).unwrap();
    fs::write(bed.new_dir(), "a file").unwrap();
    let runner = Scripted::new(vec![c0()]);
    assert!(bed.run_clone(&runner).is_err());
    assert_eq!(fs::read(bed.new_dir()).unwrap(), b"a file");
}

#[test]
fn a_link_put_at_new_while_git_runs_is_not_followed_by_the_cleanup() {
    let bed = Bed::new("race-new", ADDRESS, None);
    let victim = bed.root.join("victim");
    fs::create_dir_all(&victim).unwrap();
    fs::write(victim.join("precious.txt"), "precious").unwrap();
    let new = bed.new_dir();
    let target = victim.clone();
    // On C1 the directory that git made is replaced by a link, and C1 then fails.
    let runner =
        Scripted::new(vec![c0(), failing(K::Clone, 128, "fatal: boom")]).after(move |_, call| {
            if call.kind == K::Clone {
                fs::remove_dir_all(&new).unwrap();
                symlink(&target, &new).unwrap();
            }
        });
    assert!(bed.run_clone(&runner).is_err());
    assert_eq!(fs::read(victim.join("precious.txt")).unwrap(), b"precious");
    assert!(
        fs::symlink_metadata(bed.new_dir())
            .unwrap()
            .file_type()
            .is_symlink(),
        "the cleanup removes a directory that it made, not a link"
    );
}

#[test]
fn a_link_put_at_new_after_git_clone_returns_is_not_read_through_and_not_renamed() {
    // The link goes in after call number `swap_after` (a successful one); the calls that follow
    // it must not run, the rename must not happen, no pin is written and nothing is removed.
    struct Case {
        name: &'static str,
        pin: Option<&'static str>,
        steps: Vec<Step>,
        swap_after: usize,
        kinds: &'static [K],
    }
    let cases = [
        Case {
            name: "link-after-c1",
            pin: None,
            steps: vec![c0(), c1()],
            swap_after: 1,
            kinds: &[K::Version, K::Clone],
        },
        Case {
            name: "link-after-last-read",
            pin: None,
            steps: vec![c0(), c1(), c2(H1)],
            swap_after: 2,
            kinds: &[K::Version, K::Clone, K::HasCommit],
        },
        Case {
            name: "link-after-switch",
            pin: Some(H2),
            steps: vec![c0(), c1(), c2(H1), c2(H2), c4()],
            swap_after: 4,
            kinds: &[K::Version, K::Clone, K::HasCommit, K::HasCommit, K::Switch],
        },
    ];
    for Case {
        name,
        pin,
        steps,
        swap_after,
        kinds,
    } in cases
    {
        let bed = Bed::new(name, ADDRESS, pin);
        let victim = bed.root.join("victim");
        fs::create_dir_all(victim.join(".git")).unwrap();
        fs::write(victim.join("precious.txt"), "precious").unwrap();
        let victim_before = files(&victim);
        let before = bed.snapshot();
        let new = bed.new_dir();
        let target = victim.clone();
        let runner = Scripted::new(steps).after(move |n, _| {
            if n == swap_after {
                fs::remove_dir_all(&new).unwrap();
                symlink(&target, &new).unwrap();
            }
        });

        let error = bed.run_clone(&runner).unwrap_err();

        assert!(
            matches!(&error, GitFailure::NotAllowed(text) if text.contains("not a directory that noted made")),
            "{name}: {error:?}"
        );
        runner.expect(kinds);
        assert_eq!(
            files(&victim),
            victim_before,
            "{name}: the target is as it was"
        );
        assert!(
            fs::symlink_metadata(bed.new_dir())
                .unwrap()
                .file_type()
                .is_symlink(),
            "{name}: the link is still there and was not removed"
        );
        assert!(
            fs::symlink_metadata(bed.clone_dir()).is_err(),
            "{name}: nothing was renamed"
        );
        assert!(bed.changed_since(&before).is_empty(), "{name}: no pin");
    }
}

#[test]
fn a_new_that_git_ran_beside_and_somebody_took_away_stops_the_action_and_removes_nothing() {
    let bed = Bed::new("gone-new", ADDRESS, None);
    let before = bed.snapshot();
    let new = bed.new_dir();
    let runner = Scripted::new(vec![c0(), c1()]).after(move |_, call| {
        if call.kind == K::Clone {
            fs::remove_dir_all(&new).unwrap();
        }
    });
    let error = bed.run_clone(&runner).unwrap_err();
    assert!(
        matches!(&error, GitFailure::NotAllowed(text) if text.contains("was taken away while git was running")),
        "{error:?}"
    );
    runner.expect(&[K::Version, K::Clone]);
    assert!(fs::symlink_metadata(bed.new_dir()).is_err());
    assert!(fs::symlink_metadata(bed.clone_dir()).is_err());
    assert!(bed.changed_since(&before).is_empty());
}

#[test]
fn a_link_at_the_clone_or_at_its_dot_git_is_broken_and_nothing_follows_it() {
    // The directory behind each link looks like a good clone: if it were followed the action
    // would go on. `inspect` runs no git; `clone` and `update` stop after C0.
    for (name, at_git) in [("link-clone-dir", false), ("link-dot-git", true)] {
        let bed = Bed::new(name, ADDRESS, Some(H1));
        let repos = bed.calls().repos_dir().to_path_buf();
        fs::create_dir_all(&repos).unwrap();
        let victim = bed.root.join("victim");
        fs::create_dir_all(victim.join(".git")).unwrap();
        fs::write(victim.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(victim.join("mine.txt"), "my own file\n").unwrap();
        let victim_before = files(&victim);
        if at_git {
            fs::create_dir_all(bed.clone_dir()).unwrap();
            fs::write(bed.clone_dir().join("mine.txt"), "mine").unwrap();
            symlink(victim.join(".git"), bed.clone_dir().join(".git")).unwrap();
        } else {
            symlink(&victim, bed.clone_dir()).unwrap();
        }
        let before = bed.snapshot();
        let link = if at_git {
            bed.clone_dir().join(".git")
        } else {
            bed.clone_dir()
        };

        let (state, runner) = state_of(&bed, vec![]);
        assert!(matches!(state, CloneState::Broken), "{name}: {state:?}");
        assert!(runner.calls().is_empty(), "{name}: inspect runs no git");

        let runner = Scripted::new(vec![c0()]);
        let error = bed.run_clone(&runner).unwrap_err();
        assert!(
            matches!(&error, GitFailure::NotAllowed(text) if text.contains("is not a git repository")),
            "{name}: {error:?}"
        );
        runner.expect(&[K::Version]);

        let runner = Scripted::new(vec![c0()]);
        let error = bed.run_update(&runner).unwrap_err();
        assert!(
            matches!(&error, GitFailure::NotAllowed(text) if text.contains("is not a git repository")),
            "{name}: {error:?}"
        );
        runner.expect(&[K::Version]);

        assert_eq!(
            files(&victim),
            victim_before,
            "{name}: the target is as it was"
        );
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "{name}: the link is still there"
        );
        assert!(!bed.new_dir().exists(), "{name}: no `.new-` was made");
        assert!(
            bed.changed_since(&before).is_empty(),
            "{name}: nothing written"
        );
    }
}

#[test]
fn a_failing_action_never_removes_the_clone_or_anything_beside_it() {
    let bed = bed_with_clone("keep-clone", Some(H2));
    let repos = bed.calls().repos_dir().to_path_buf();
    let sibling = repos.join(format!(".new-{}-other1", bed.item));
    fs::create_dir_all(&sibling).unwrap();
    fs::write(sibling.join("keep.txt"), "keep").unwrap();
    let before = files(&bed.clone_dir());
    let steps = |last: Step| {
        joined(vec![
            vec![c0()],
            reads_behind(H1, H2, Some("main"), "", None),
            vec![last],
        ])
    };
    // clone: C4 fails with an error; update: C3 fails; both on the clone that exists.
    let runner = Scripted::new(steps(failing(K::Switch, 2, "boom")));
    assert!(bed.run_clone(&runner).is_err());
    let runner = Scripted::new(joined(vec![
        vec![c0()],
        reads_behind(H1, H2, Some("main"), "", None),
        vec![failing(K::FetchTip, 128, "fatal: boom")],
    ]));
    assert!(bed.run_update(&runner).is_err());
    assert_eq!(files(&bed.clone_dir()), before, "the clone is as it was");
    assert_eq!(fs::read(sibling.join("keep.txt")).unwrap(), b"keep");
    assert!(
        !bed.new_dir().exists(),
        "an existing clone never gets a `.new-`"
    );
}

// ---------------------------------------------------------------------------------------------
// inspect
// ---------------------------------------------------------------------------------------------

fn state_of(bed: &Bed, steps: Vec<Step>) -> (CloneState, Scripted) {
    let runner = Scripted::new(steps);
    let state = inspect(&runner, bed.store.dir(), &bed.target(), &Cancel::new()).unwrap();
    (state, runner)
}

#[test]
fn inspect_without_a_clone_runs_no_git_and_a_file_or_a_plain_directory_is_broken() {
    let bed = Bed::new("inspect-none", ADDRESS, Some(H1));
    let (state, runner) = state_of(&bed, vec![]);
    assert!(matches!(state, CloneState::NoClone));
    assert!(runner.calls().is_empty(), "no clone: no git run");

    fs::create_dir_all(bed.clone_dir()).unwrap();
    let (state, runner) = state_of(&bed, vec![]);
    assert!(matches!(state, CloneState::Broken), "{state:?}");
    assert!(runner.calls().is_empty());

    fs::remove_dir_all(bed.clone_dir()).unwrap();
    fs::write(bed.clone_dir(), "a file").unwrap();
    let (state, runner) = state_of(&bed, vec![]);
    assert!(matches!(state, CloneState::Broken), "{state:?}");
    assert!(runner.calls().is_empty());

    // A link is not a clone and is not followed.
    fs::remove_file(bed.clone_dir()).unwrap();
    symlink(bed.root.join("items"), bed.clone_dir()).unwrap();
    let (state, runner) = state_of(&bed, vec![]);
    assert!(matches!(state, CloneState::Broken), "{state:?}");
    assert!(runner.calls().is_empty());
}

#[test]
fn inspect_says_broken_when_git_says_it_is_not_a_repository_and_elsewhere_after_c6_alone() {
    let bed = bed_with_clone("inspect-broken", Some(H1));
    let (state, runner) = state_of(
        &bed,
        vec![(
            K::Origin,
            FakeAnswer::code(
                128,
                &["fatal: not a git repository (or any of the parent directories): .git"],
            ),
        )],
    );
    assert!(matches!(state, CloneState::Broken), "{state:?}");
    runner.expect(&[K::Origin]);

    let (state, runner) = state_of(&bed, vec![c6("https://example.org/team/other.git")]);
    assert!(
        matches!(&state, CloneState::Elsewhere { origin, expected } if origin == "https://example.org/team/other.git" && expected == ADDRESS),
        "{state:?}"
    );
    runner.expect(&[K::Origin]);

    // No origin at all.
    let (state, _) = state_of(&bed, vec![(K::Origin, FakeAnswer::code(1, &[]))]);
    assert!(matches!(state, CloneState::Elsewhere { .. }), "{state:?}");

    // A value that was cut can never equal an address.
    let (state, _) = state_of(&bed, vec![c6(&format!("{ADDRESS}{}", "x".repeat(300_000)))]);
    assert!(matches!(state, CloneState::Elsewhere { .. }), "{state:?}");
}

const OTHER: &str = "https://example.invalid/other/repo.git";

/// The answers of C6 that are not exactly one value, with what the sentence must say, and
/// whether it may still offer `git remote set-url` (it can only change one value).
fn answers_that_are_not_one_value() -> Vec<(String, &'static str, bool)> {
    const SEVERAL: &str = "more than one address";
    const NOT_A_LIST: &str = "an answer of git that is not a list of addresses";
    vec![
        (format!("{ADDRESS}\0{OTHER}\0"), SEVERAL, false),
        (format!("{OTHER}\0{ADDRESS}\0"), SEVERAL, false),
        (format!("{ADDRESS}\0{ADDRESS}\0"), SEVERAL, false),
        (format!("{ADDRESS}\0\0"), SEVERAL, false),
        (
            format!("{ADDRESS}\0{OTHER}\0{ADDRESS}\0{OTHER}\0{ADDRESS}\0"),
            SEVERAL,
            false,
        ),
        (ADDRESS.to_string(), NOT_A_LIST, false),
        (format!("{ADDRESS}\0x"), NOT_A_LIST, false),
        (String::new(), NOT_A_LIST, false),
        ("\0".to_string(), "the clone's origin is (empty)", true),
    ]
}

#[test]
fn a_c6_that_is_not_exactly_one_value_is_elsewhere_from_c6_alone() {
    let bed = bed_with_clone("inspect-origin-list", Some(H1));
    for (stdout, shown, _) in answers_that_are_not_one_value() {
        let (state, runner) = state_of(&bed, vec![(K::Origin, FakeAnswer::ok(&stdout))]);
        let CloneState::Elsewhere { origin, expected } = &state else {
            panic!("{stdout:?}: {state:?}");
        };
        assert_eq!(expected, ADDRESS);
        let text = state.to_string();
        assert!(
            text.contains(shown) || origin.contains(shown),
            "{stdout:?}: {text}"
        );
        assert!(!text.contains('\0') && !text.contains('\n'), "{text:?}");
        assert!(text.chars().count() < 600, "one bounded line: {text}");
        runner.expect(&[K::Origin]);
    }

    // Two values name both, in the order git printed them: never only the address's.
    let (state, _) = state_of(
        &bed,
        vec![(K::Origin, FakeAnswer::ok(&format!("{ADDRESS}\0{OTHER}\0")))],
    );
    let text = state.to_string();
    assert!(text.contains(&format!("(2): {ADDRESS}, {OTHER}")), "{text}");
    let (state, _) = state_of(
        &bed,
        vec![(K::Origin, FakeAnswer::ok(&format!("{OTHER}\0{ADDRESS}\0")))],
    );
    let text = state.to_string();
    assert!(text.contains(&format!("(2): {OTHER}, {ADDRESS}")), "{text}");

    // Control: exactly one value that is the address is the address's, as before.
    let (state, runner) = state_of(&bed, reads_at_pin(H1, Some("main"), "", None));
    assert!(matches!(state, CloneState::AtPin { .. }), "{state:?}");
    runner.expect(&[K::Origin, K::State, K::HasCommit, K::Shallow]);
}

#[test]
fn clone_and_update_stop_on_a_c6_that_is_not_exactly_one_value_and_run_nothing_else() {
    for (n, (stdout, shown, set_url)) in answers_that_are_not_one_value().into_iter().enumerate() {
        let bed = bed_with_clone(&format!("origin-list-{n}"), Some(H2));
        let before = bed.snapshot();
        let head = head_file(&bed);
        for action in ["clone", "update"] {
            let runner = Scripted::new(vec![c0(), (K::Origin, FakeAnswer::ok(&stdout))]);
            let error = match action {
                "clone" => bed.run_clone(&runner).unwrap_err(),
                _ => bed.run_update(&runner).unwrap_err(),
            };
            let GitFailure::NotAllowed(text) = &error else {
                panic!("{action} {stdout:?}: {error:?}");
            };
            assert!(text.contains(shown), "{action} {stdout:?}: {text}");
            assert!(text.contains("noted repo clone"), "{text}");
            assert_eq!(text.contains("remote set-url"), set_url, "{text}");
            // No C3, no C3b, no C4: the answer of C6 ends the action.
            runner.expect(&[K::Version, K::Origin]);
            // No pin_repository: the store is what it was, and so is the clone.
            assert!(bed.changed_since(&before).is_empty(), "{action} {stdout:?}");
            assert_eq!(head_file(&bed), head);
        }
    }
}

#[test]
fn inspect_reads_every_state_with_local_calls_only() {
    let bed = bed_with_clone("inspect-states", Some(H2));
    let nopin = bed_with_clone("inspect-nopin", None);
    let (state, runner) = state_of(&nopin, reads_no_pin(H1, Some("main"), "", None));
    assert!(
        matches!(state, CloneState::NoPin { flags } if flags == Default::default()),
        "{state:?}"
    );
    runner.expect(&[K::Origin, K::State, K::Shallow]);

    let (state, _) = state_of(&bed, reads_at_pin(H2, Some("main"), "", None));
    assert!(
        matches!(&state, CloneState::AtPin { commit, branch, .. } if commit == H2 && branch.as_deref() == Some("main")),
        "{state:?}"
    );
    let (state, runner) = state_of(&bed, reads_behind(H1, H2, Some("main"), "", None));
    assert!(
        matches!(state, CloneState::Behind { by: 2, .. }),
        "{state:?}"
    );
    runner.expect(&[
        K::Origin,
        K::State,
        K::HasCommit,
        K::Ancestor,
        K::Ancestor,
        K::Count,
        K::Shallow,
    ]);
    let (state, _) = state_of(
        &bed,
        vec![
            c6(ADDRESS),
            c5(H3, Some("main"), ""),
            c2(H2),
            c8(true),
            c9(3),
            c10(),
        ],
    );
    assert!(
        matches!(state, CloneState::Ahead { by: 3, .. }),
        "{state:?}"
    );
    let (state, _) = state_of(
        &bed,
        vec![
            c6(ADDRESS),
            c5(H3, Some("main"), ""),
            c2(H2),
            c8(false),
            c8(false),
            c10(),
        ],
    );
    assert!(
        matches!(&state, CloneState::Diverged { head, pin, .. } if head == H3 && pin == H2),
        "{state:?}"
    );
    let (state, _) = state_of(
        &bed,
        vec![c6(ADDRESS), c5(H1, Some("main"), ""), c2_absent(), c10()],
    );
    assert!(
        matches!(&state, CloneState::PinMissing { pin, .. } if pin == H2),
        "{state:?}"
    );
}

#[test]
fn inspect_flags_tracked_changes_shallow_and_the_head_that_no_ref_holds() {
    let bed = bed_with_clone("inspect-flags", Some(H2));
    // A line on standard error with an exit code of 0 and no entry counts as tracked changes.
    let (state, _) = state_of(
        &bed,
        vec![
            c6(ADDRESS),
            (
                K::State,
                FakeAnswer {
                    result: Ok(GitOutput {
                        code: Some(0),
                        stdout: format!("# branch.oid {H2}\0# branch.head main\0").into_bytes(),
                        stderr_tail: vec!["sub/s.txt: Permission denied".into()],
                    }),
                    progress: vec![],
                    expect: None,
                },
            ),
            c2(H2),
            c10(),
        ],
    );
    assert!(
        matches!(state, CloneState::AtPin { flags, .. } if flags.tracked_changes && !flags.head_on_no_ref),
        "{state:?}"
    );

    // A detached HEAD: C7 empty is `head_on_no_ref`, a name is not.
    let (state, _) = state_of(&bed, reads_at_pin(H2, None, "", Some("")));
    assert!(
        matches!(state, CloneState::AtPin { flags, .. } if flags.head_on_no_ref),
        "{state:?}"
    );
    let (state, _) = state_of(&bed, reads_at_pin(H2, None, "", Some("refs/tags/v1")));
    assert!(
        matches!(state, CloneState::AtPin { flags, .. } if !flags.head_on_no_ref),
        "{state:?}"
    );

    // Shallow, from C10.
    let (state, _) = state_of(
        &bed,
        vec![
            c6(ADDRESS),
            c5(H2, Some("main"), ""),
            c2(H2),
            (K::Shallow, FakeAnswer::ok("true\n")),
        ],
    );
    assert!(
        matches!(state, CloneState::AtPin { flags, .. } if flags.shallow),
        "{state:?}"
    );
}

#[test]
fn inspect_reads_an_operation_from_the_files_in_git_and_asks_git_nothing_about_it() {
    let bed = bed_with_clone("inspect-op", Some(H2));
    let steps = || reads_at_pin(H2, Some("main"), "", None);
    let (_, plain) = state_of(&bed, steps());
    fs::write(bed.clone_dir().join(".git/rebase-merge"), "").unwrap();
    let (state, runner) = state_of(&bed, steps());
    assert!(
        matches!(state, CloneState::AtPin { flags, .. } if flags.operation == Some(Operation::Rebase)),
        "{state:?}"
    );
    assert_eq!(
        runner.fake.kinds(),
        plain.fake.kinds(),
        "the same calls as without it"
    );
}

#[test]
fn inspect_runs_only_local_calls_and_never_c0() {
    let bed = bed_with_clone("inspect-local", Some(H2));
    let local = [
        K::HasCommit,
        K::State,
        K::Origin,
        K::Orphan,
        K::Ancestor,
        K::Count,
        K::Shallow,
    ];
    let cases = [
        reads_at_pin(H2, None, DIRTY, Some("")),
        reads_behind(H1, H2, None, "", Some("refs/heads/x")),
    ];
    for steps in cases {
        let (_, runner) = state_of(&bed, steps);
        runner.audited();
        for kind in runner.fake.kinds() {
            assert!(local.contains(&kind), "{kind:?} is not a local call");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R1: nothing but the actions starts git
// ---------------------------------------------------------------------------------------------

struct Panicking;

impl GitRunner for Panicking {
    fn run(
        &self,
        call: &GitCall,
        _: &Cancel,
        _: &mut dyn FnMut(&str),
    ) -> Result<GitOutput, GitError> {
        panic!("a runner was asked to run {:?}", call.kind);
    }
}

const ROLE: &str = "NOTED_TEST_ROLE";
const R1_TEST: &str = "opening_reading_and_listing_a_store_with_repositories_start_no_git";

/// What a process that opens a store, builds its index, reads an item and checks it does; run in
/// a child whose `PATH` starts with a `git` that records every start.
fn role_r1() {
    for with_clone in [false, true] {
        let bed = Bed::new(&format!("r1-{with_clone}"), ADDRESS, Some(H1));
        if with_clone {
            bed.make_clone();
        }
        let store = Store::open(bed.store.dir()).unwrap();
        let index = Index::build(&store).unwrap();
        assert!(!index.entries().is_empty());
        let (item, _) = ops::load_item(&store, &bed.item).unwrap();
        assert_eq!(
            item.resource(&bed.rid).unwrap().git_pin.as_deref(),
            Some(H1)
        );
        let _ = store.inconsistent_docs().unwrap();
        // The ops of repositories write the store and run nothing.
        ops::edit_repository(
            &store,
            &bed.item,
            &bed.rid,
            RepositoryPatch {
                title: Some(Some("a title".into())),
                ..Default::default()
            },
            bed.seen(),
            "test",
        )
        .unwrap();
        // `inspect` on a missing clone asks no runner anything; a runner that panics proves it.
        if !with_clone {
            let state = inspect(&Panicking, store.dir(), &bed.target(), &Cancel::new()).unwrap();
            assert!(matches!(state, CloneState::NoClone));
            let fake = FakeGit::new();
            inspect(&fake, store.dir(), &bed.target(), &Cancel::new()).unwrap();
            assert!(fake.calls().is_empty());
        }
    }
    println!("ROLE-OK r1");
}

/// This process cannot change its environment (that needs `unsafe`), so the case starts the test
/// binary again with a `git` first on `PATH` that records every start, and the child opens a
/// store with a repository, builds the index, reads the item, runs `inconsistent_docs` and
/// `inspect` on a missing clone. The process-level half of R1 (the commands `noted show`,
/// `doctor` and `sync`, and the server's pages) is WP-176's.
#[test]
fn opening_reading_and_listing_a_store_with_repositories_start_no_git() {
    if std::env::var(ROLE).as_deref() == Ok("r1") {
        return role_r1();
    }
    let root = Bed::root("r1-parent");
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let marker = root.join("git-was-started");
    let script = format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 1\n", marker.display());
    fs::write(bin.join("git"), script).unwrap();
    fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut path = OsString::from(bin.as_os_str());
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into()));

    // The control: the script records a start.
    let status = Command::new("git")
        .arg("--version")
        .env("PATH", &path)
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success());
    assert!(
        marker.exists(),
        "the recording git is not first on PATH: the case shows nothing"
    );
    fs::remove_file(&marker).unwrap();

    let exe = std::env::current_exe().unwrap();
    let child = Command::new(exe)
        .args(["--exact", R1_TEST, "--nocapture", "--test-threads=1"])
        .env(ROLE, "r1")
        .env("PATH", &path)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&child.stdout);
    let err = String::from_utf8_lossy(&child.stderr);
    assert!(
        child.status.success() && out.contains("ROLE-OK r1"),
        "the child failed:\n{out}\n{err}"
    );
    assert!(
        !marker.exists(),
        "git was started: {}",
        fs::read_to_string(&marker).unwrap_or_default()
    );
    let _ = fs::remove_dir_all(&root);
}

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// The other half of `boundary.rs`'s `no_other_crate_starts_git`, which looks for the literal
/// `Command::new("git"`: here every process that a source of another crate starts is on a list, with
/// the program as the source writes it, so that a `git` that arrives through a variable, a constant
/// or a configuration is a new line in this list and not a gap. A source that is a test inside
/// `src` (`crash_test.rs`, the tests of `checkpoint.rs`) starts the test binary or `sh`.
#[test]
fn every_process_that_a_source_outside_noted_git_starts_is_on_the_list_and_none_is_git() {
    let allowed: [(&str, &str); 9] = [
        (
            "noted-core/src/store/crash_test.rs",
            "std::env::current_exe()",
        ),
        ("noted-archive/src/command.rs", "\"/bin/sh\""),
        ("noted-archive/src/command.rs", "&argv[0]"),
        ("noted-archive/src/command.rs", "\"mkfifo\""),
        ("noted-tui/src/term.rs", "&cmd[0]"),
        ("noted-tui/src/worker.rs", "program"),
        ("noted-sync/src/engine/checkpoint.rs", "exe"),
        (
            "noted-sync/src/engine/checkpoint.rs",
            "std::env::current_exe()",
        ),
        ("noted-sync/src/engine/checkpoint.rs", "\"sh\""),
    ];
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = 0;
    for entry in fs::read_dir(&crates).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "noted-git" || !entry.path().is_dir() {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&entry.path().join("src"), &mut files);
        for file in files {
            let relative = format!(
                "{name}/{}",
                file.strip_prefix(entry.path().join("")).unwrap().display()
            );
            let text = fs::read_to_string(&file).unwrap();
            for (at, _) in text.match_indices("Command::new(") {
                if text[..at].ends_with("clap::") {
                    continue;
                }
                let line = text[at + "Command::new(".len()..].lines().next().unwrap();
                let program = line
                    .trim_end_matches([';', ')'])
                    .trim_end_matches(".unwrap()");
                found += 1;
                assert!(
                    !program.to_lowercase().contains("git"),
                    "{relative} starts {program}"
                );
                assert!(
                    allowed
                        .iter()
                        .any(|(file, expr)| *file == relative && program.starts_with(expr)),
                    "{relative} starts a process that is not on the list: {line}"
                );
            }
        }
    }
    assert!(
        found >= 9,
        "the scan found {found} starts: it reads nothing"
    );
}
