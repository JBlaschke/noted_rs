//! Interrupt real writers at document replacement and journal I/O boundaries. Faults are
//! compiled only into the unit-test binary and armed only on the calling thread.

use std::cell::Cell;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{ACTOR_FS, BatchAction, BatchDoc, Expect, Store, StoreError};
use crate::{DocPath, Hash, ItemId, Workflow};

thread_local! {
    static RENAMES: Cell<usize> = const { Cell::new(0) };
    static JOURNAL: Cell<bool> = const { Cell::new(false) };
    static TORN_SEQ: Cell<Option<u64>> = const { Cell::new(None) };
    static FAIL_SYNC: Cell<bool> = const { Cell::new(false) };
}
const READY: &str = "document replaced while locked";
const CHILD_DIR: &str = "NOTED_WP12_CRASH_TEST_CHILD_DIR";
const MODE: &str = "NOTED_WP12_CRASH_TEST_MODE";

pub(super) fn after_replace() {
    if let Some(remaining) = RENAMES.get().checked_sub(1) {
        RENAMES.set(remaining);
        if remaining == 0 {
            pause();
        }
    }
}

pub(super) fn after_operation_line() {
    if JOURNAL.get() {
        pause();
    }
}

pub(super) fn interrupt_line(file: &mut File, seq: u64, line: &[u8]) -> io::Result<()> {
    if TORN_SEQ.get() == Some(seq) {
        file.write_all(&line[..line.len() / 2])?;
        pause();
        return Err(io::Error::other("injected short journal write"));
    }
    Ok(())
}

pub(super) fn check_journal_sync() -> io::Result<()> {
    if FAIL_SYNC.get() {
        return Err(io::Error::other("injected journal sync failure"));
    }
    Ok(())
}

fn pause() {
    let mut out = io::stdout().lock();
    writeln!(out, "\n{READY}").unwrap();
    out.flush().unwrap();
    // Parent exit closes the pipe. Only the I/O-failure test explicitly resumes the writer.
    let mut signal = [0];
    io::stdin().read_exact(&mut signal).unwrap();
    assert_eq!(signal, *b"+");
}

#[test]
fn killed_writer_releases_lock_and_reopen_repairs_rename() {
    let doc = DocPath::workflow("simple").unwrap();
    let bytes = [Workflow::simple().to_bytes().as_slice(), b"# changed\n"].concat();
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let writer = Store::open(Path::new(&dir)).unwrap();
        let (_, hash) = writer.read(&doc).unwrap().unwrap();
        RENAMES.set(1);
        writer
            .write(&doc, &bytes, Expect::Hash(hash), "writer")
            .unwrap();
        panic!("the writer passed the synchronization point");
    }

    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "crash test").unwrap();
    let head = store.head_seq();
    let journal = store.state_dir().join("changes.jsonl");
    let before = fs::read(&journal).unwrap();
    let lock = File::options()
        .read(true)
        .write(true)
        .open(store.state_dir().join("lock"))
        .unwrap();
    let mut child = paused_writer(
        dir.path(),
        "killed_writer_releases_lock_and_reopen_repairs_rename",
        "single",
    );
    let held = fs4::FileExt::try_lock(&lock);
    let replaced = fs::read(dir.path().join(doc.as_str()));
    let unappended = fs::read(&journal);
    child.kill().unwrap();
    let exit = child.wait().unwrap();
    assert!(!exit.success());
    assert!(matches!(held, Err(fs4::TryLockError::WouldBlock)));
    assert_eq!(replaced.unwrap(), bytes);
    assert_eq!(unappended.unwrap(), before);
    fs4::FileExt::try_lock(&lock).expect("child exit released the lock");
    drop(lock);

    let recovered = Store::open(dir.path()).unwrap();
    let changes = recovered.changes_since(head, 2).unwrap().changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].seq, head + 1);
    assert_eq!(changes[0].path, doc);
    assert_eq!(changes[0].actor, ACTOR_FS);
    assert_eq!(changes[0].hash, Some(Hash::of(&bytes)));
    assert!(store.reconcile().unwrap().is_empty());
}

fn paused_writer(dir: &Path, test: &str, mode: &str) -> std::process::Child {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("store::crash_test::{test}"),
            "--nocapture",
        ])
        .env(CHILD_DIR, dir)
        .env(MODE, mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let pipe = thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        for line in (&mut reader).lines().map_while(Result::ok) {
            if line == READY {
                let _ = tx.send(());
                break;
            }
        }
        reader.into_inner()
    });
    if let Err(error) = rx.recv_timeout(Duration::from_secs(10)) {
        let _ = child.kill();
        let _ = child.wait();
        panic!("writer did not reach {mode}: {error}");
    }
    child.stdout = Some(pipe.join().unwrap());
    child
}

fn kill_at(dir: &Path, test: &str, mode: &str) {
    let mut child = paused_writer(dir, test, mode);
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
}

// Register on the same queue as subscribe(), driving refresh explicitly so the watcher
// cannot independently retry between the injected fault and assertions.
fn receiver(store: &Store) -> mpsc::Receiver<super::Change> {
    let (tx, rx) = mpsc::channel();
    store.inner.journal.lock().unwrap().subscribers.push(tx);
    rx
}

#[test]
fn reconcile_publishes_a_failed_sync_only_after_a_durable_retry() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    let peer = Store::open(dir.path()).unwrap();
    let local = receiver(&store);
    let remote = receiver(&peer);
    let head = store.plan_head().unwrap();
    let created = DocPath::workflow("z").unwrap();
    let deleted = DocPath::workflow("simple").unwrap();
    fs::write(dir.path().join(created.as_str()), b"external").unwrap();
    fs::remove_file(dir.path().join(deleted.as_str())).unwrap();

    FAIL_SYNC.set(true);
    assert!(matches!(store.reconcile(), Err(StoreError::Io(_))));
    for handle in [&store, &peer] {
        assert!(matches!(handle.feed_info(), Err(StoreError::Io(_))));
        assert!(matches!(
            handle.feed_changes(head, 10),
            Err(StoreError::Io(_))
        ));
        assert!(matches!(handle.plan_head(), Err(StoreError::Io(_))));
        assert_eq!(handle.head_seq(), head);
    }
    assert!(local.try_iter().next().is_none());
    assert!(remote.try_iter().next().is_none());

    FAIL_SYNC.set(false);
    let journal = store.state_dir().join("changes.jsonl");
    let before_retry = fs::read(&journal).unwrap();
    assert_eq!(peer.feed_info().unwrap().1, head + 2);
    assert_eq!(peer.feed_changes(head, 10).unwrap().changes.len(), 2);
    // An editor can change this path again before the retry. Deliver both versions.
    fs::write(dir.path().join(created.as_str()), b"revised").unwrap();
    let retried = store.reconcile().unwrap();
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].seq, head + 3);
    assert!(fs::read(journal).unwrap().starts_with(&before_retry));
    assert_eq!(peer.plan_head().unwrap(), head + 3);
    let changes: Vec<_> = local.try_iter().collect();
    assert_eq!(changes, remote.try_iter().collect::<Vec<_>>());
    assert_eq!(changes.len(), 3);
    for (i, (path, hash)) in [
        (&created, Some(Hash::of(b"external"))),
        (&deleted, None),
        (&created, Some(Hash::of(b"revised"))),
    ]
    .into_iter()
    .enumerate()
    {
        let c = &changes[i];
        assert_eq!(
            (&c.path, c.hash, c.seq, c.actor.as_str()),
            (path, hash, head + 1 + i as u64, ACTOR_FS)
        );
    }
    FAIL_SYNC.set(true);
    assert!(store.reconcile().unwrap().is_empty()); // No unread tail or changes to sync.
    FAIL_SYNC.set(false);
}

#[test]
fn interrupted_reconcile_resumes_after_complete_lines_and_discards_a_torn_line() {
    const TEST: &str =
        "interrupted_reconcile_resumes_after_complete_lines_and_discards_a_torn_line";
    let first = DocPath::workflow("a").unwrap();
    let second = DocPath::workflow("b").unwrap();
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let writer = Store::open(Path::new(&dir)).unwrap();
        let head = writer.plan_head().unwrap();
        for path in [&second, &first] {
            fs::write(writer.dir().join(path.as_str()), path.as_str()).unwrap();
        }
        TORN_SEQ.set(Some(head + 2));
        assert!(matches!(writer.reconcile(), Err(StoreError::Io(_))));
        TORN_SEQ.set(None);
        let retried = writer.reconcile().unwrap();
        assert_eq!(retried.len(), 1);
        assert_eq!(retried[0].path, second);
        return;
    }

    for mode in ["kill", "retry"] {
        let dir = tempfile::tempdir().unwrap();
        let peer = Store::init(dir.path(), "test").unwrap();
        let head = peer.plan_head().unwrap();
        let mut child = paused_writer(dir.path(), TEST, mode);
        if mode == "kill" {
            child.kill().unwrap();
            assert!(!child.wait().unwrap().success());
            let retried = peer.reconcile().unwrap();
            assert_eq!(retried.len(), 1);
            assert_eq!(retried[0].path, second);
        } else {
            child.stdin.take().unwrap().write_all(b"+").unwrap();
            assert!(child.wait().unwrap().success());
        }
        let entries = peer.changes_since(head, 10).unwrap().changes;
        assert_eq!(entries.len(), 2);
        for (i, path) in [&first, &second].into_iter().enumerate() {
            let c = &entries[i];
            assert_eq!(c.seq, head + 1 + i as u64);
            assert_eq!(&c.path, path);
            assert_eq!(c.hash, Some(Hash::of(path.as_str().as_bytes())));
            assert_eq!(c.actor, ACTOR_FS);
        }
        let next = peer.delete(&second, Expect::Any, "next").unwrap();
        assert_eq!(next.seq, head + 3);
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.plan_head().unwrap(), next.seq);
        assert_eq!(reopened.changes_since(head + 2, 1).unwrap().changes, [next]);
    }
}

fn crash_plan() -> Vec<BatchDoc> {
    let simple = Workflow::simple().to_bytes();
    let log = DocPath::events(&"00000000000000000000000001".parse().unwrap());
    vec![
        BatchDoc {
            path: DocPath::workflow("simple").unwrap(),
            expected: Some(Hash::of(&simple)),
            action: BatchAction::Delete,
        },
        BatchDoc {
            path: log,
            expected: Some(Hash::of(b"prior\xff\n")),
            action: BatchAction::Write(b"prior\xff\nevent\n".to_vec()),
        },
        BatchDoc {
            path: DocPath::workflow("created").unwrap(),
            expected: None,
            action: BatchAction::Write(simple.clone()),
        },
        BatchDoc {
            path: DocPath::workflow("last").unwrap(),
            expected: None,
            action: BatchAction::Write(simple),
        },
    ]
}

#[test]
fn late_filesystem_failure_undoes_installed_renames_before_returning() {
    let batch = crash_plan();
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let writer = Store::open(Path::new(&dir)).unwrap();
        RENAMES.set(3);
        assert!(matches!(
            writer.apply_batch(None, &batch, "writer"),
            Err(StoreError::Io(_))
        ));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    store
        .write(&batch[1].path, b"prior\xff\n", Expect::Absent, "setup")
        .unwrap();
    let journal = store.state_dir().join("changes.jsonl");
    let saved = fs::read(&journal).unwrap();
    let mut child = paused_writer(
        dir.path(),
        "late_filesystem_failure_undoes_installed_renames_before_returning",
        "io",
    );
    let last = store.dir().join(batch[3].path.as_str());
    fs::create_dir(&last).unwrap();
    child.stdin.take().unwrap().write_all(b"+").unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(fs::read(&journal).unwrap(), saved);
    assert_eq!(
        store.read(&batch[0].path).unwrap().unwrap().0,
        Workflow::simple().to_bytes()
    );
    assert_eq!(
        store.read(&batch[1].path).unwrap().unwrap().0,
        b"prior\xff\n"
    );
    assert!(store.read(&batch[2].path).unwrap().is_none());
    fs::remove_dir(last).unwrap();
    assert_eq!(
        store
            .apply_batch(None, &batch, "retry")
            .unwrap()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn killed_batch_rolls_back_or_completes_journal_without_replaying_edits() {
    let batch = crash_plan();
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let writer = Store::open(Path::new(&dir)).unwrap();
        if std::env::var(MODE).unwrap() == "journal" {
            JOURNAL.set(true);
        } else {
            RENAMES.set(3);
        }
        writer.apply_batch(None, &batch, "writer").unwrap();
        panic!("missed interruption point");
    }
    for mode in ["rollback", "edited", "backup", "journal"] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let log = &batch[1].path;
        store
            .write(log, b"prior\xff\n", Expect::Absent, "setup")
            .unwrap();
        let head = store.plan_head().unwrap();
        let journal = store.state_dir().join("changes.jsonl");
        let saved = fs::read(&journal).unwrap();
        kill_at(
            dir.path(),
            "killed_batch_rolls_back_or_completes_journal_without_replaying_edits",
            mode,
        );
        assert!(store.read(&batch[0].path).unwrap().is_none());
        assert_eq!(store.read(log).unwrap().unwrap().0, b"prior\xff\nevent\n");
        assert!(store.read(&batch[2].path).unwrap().is_some());
        let intent = store.state_dir().join("operation.json");
        let pending = fs::read(&intent).unwrap();
        let before_preview = fs::read(&journal).unwrap();
        assert!(
            Store::open_for_preview(dir.path())
                .unwrap_err()
                .to_string()
                .contains("needs recovery")
        );
        assert_eq!(fs::read(&intent).unwrap(), pending);
        assert_eq!(fs::read(&journal).unwrap(), before_preview);
        if matches!(mode, "edited" | "journal") {
            fs::write(store.dir().join(log.as_str()), b"outside edit").unwrap();
        }
        if mode == "backup" {
            let backup = store.state_dir().join("operation-files/old-1");
            fs::write(&backup, b"damaged private copy").unwrap();
            assert!(
                matches!(store.plan_head(), Err(StoreError::Io(e)) if e.kind() == io::ErrorKind::InvalidData)
            );
            assert_eq!(store.read(log).unwrap().unwrap().0, b"prior\xff\nevent\n");
            fs::write(backup, b"prior\xff\n").unwrap();
        }
        if mode == "journal" {
            // Exactly one line made it to disk. A second, torn line is also retryable.
            assert_eq!(
                fs::read(&journal).unwrap()[saved.len()..]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count(),
                1
            );
            File::options()
                .append(true)
                .open(&journal)
                .unwrap()
                .write_all(b"{\"seq\":")
                .unwrap();
            let reopened = Store::open(dir.path()).unwrap();
            let entries: Vec<super::Change> = BufReader::new(File::open(&journal).unwrap())
                .lines()
                .skip(head as usize)
                .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
                .collect();
            assert_eq!(entries.len(), batch.len() + 1);
            for (i, (change, doc)) in entries.iter().zip(&batch).enumerate() {
                assert_eq!(change.seq, head + 1 + i as u64);
                assert_eq!(change.path, doc.path);
                assert_eq!(change.actor, "writer");
            }
            assert_eq!(entries.last().unwrap().actor, ACTOR_FS);
            assert_eq!(reopened.read(log).unwrap().unwrap().0, b"outside edit");
            assert!(matches!(
                store.apply_batch(None, &batch, "retry"),
                Err(StoreError::Stale { .. })
            ));
            assert_eq!(store.plan_head().unwrap(), head + 5);
        } else {
            // Use an already-open handle: recovery must precede the next writer, not just open().
            assert_eq!(store.plan_head().unwrap(), head);
            assert_eq!(fs::read(&journal).unwrap(), saved);
            assert_eq!(
                store.read(&batch[0].path).unwrap().unwrap().0,
                Workflow::simple().to_bytes()
            );
            assert!(
                batch[2..]
                    .iter()
                    .all(|d| store.read(&d.path).unwrap().is_none())
            );
            if mode == "edited" {
                assert_eq!(store.read(log).unwrap().unwrap().0, b"outside edit");
                assert!(
                    matches!(store.apply_batch(None,&batch,"retry"), Err(StoreError::Stale{path,..}) if path==*log)
                );
            } else {
                assert_eq!(store.read(log).unwrap().unwrap().0, b"prior\xff\n");
                assert_eq!(
                    store
                        .apply_batch(None, &batch, "retry")
                        .unwrap()
                        .unwrap()
                        .len(),
                    batch.len()
                );
                assert_eq!(store.read(log).unwrap().unwrap().0, b"prior\xff\nevent\n");
                assert!(store.apply_batch(None, &batch, "retry").is_err());
                assert_eq!(store.plan_head().unwrap(), head + 4);
            }
        }
        assert!(!store.state_dir().join("operation.json").exists());
        assert!(!store.state_dir().join("operation-files").exists());
    }
}

#[test]
fn killed_single_item_rename_invalidates_an_open_planners_head() {
    let id: ItemId = "00000000000000000000000001".parse().unwrap();
    let item = DocPath::item(&id);
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let writer = Store::open(Path::new(&dir)).unwrap();
        RENAMES.set(1);
        writer.delete(&item, Expect::Any, "writer").unwrap();
        panic!("missed delete");
    }
    let dir = tempfile::tempdir().unwrap();
    let planner = Store::init(dir.path(), "test").unwrap();
    let bytes = format!(
        "+++\nid = \"{id}\"\nkind = \"note\"\ntitle = \"item\"\nposition = \"U\"\ncreated = \"1970-01-01T00:00:00Z\"\nupdated = \"1970-01-01T00:00:00Z\"\n+++\n"
    );
    planner
        .write(&item, bytes.as_bytes(), Expect::Absent, "setup")
        .unwrap();
    let head = planner.plan_head().unwrap();
    kill_at(
        dir.path(),
        "killed_single_item_rename_invalidates_an_open_planners_head",
        "item",
    );
    assert_eq!(
        planner.apply_batch(Some(head), &[], "planner").unwrap(),
        None
    );
    let changes = planner.changes_since(head, 2).unwrap().changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, item);
    assert_eq!(changes[0].hash, None);
}

#[test]
fn interrupted_marker_repair_can_undo_other_docs_on_reopen() {
    let simple = DocPath::workflow("simple").unwrap();
    let config = DocPath::config();
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let store = Store::open(Path::new(&dir)).unwrap();
        let (marker, _) = store.read(&config).unwrap().unwrap();
        fs::remove_file(store.dir().join(config.as_str())).unwrap();
        let bytes = Workflow::simple().to_bytes();
        let batch = [
            BatchDoc {
                path: simple,
                expected: Some(Hash::of(&bytes)),
                action: BatchAction::Delete,
            },
            BatchDoc {
                path: DocPath::workflow("created").unwrap(),
                expected: None,
                action: BatchAction::Write(bytes),
            },
            BatchDoc {
                path: config,
                expected: None,
                action: BatchAction::Write(marker),
            },
        ];
        RENAMES.set(2);
        store.apply_batch(None, &batch, "repair").unwrap();
        panic!("missed marker repair");
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    let journal = store.state_dir().join("changes.jsonl");
    let before = fs::read(&journal).unwrap();
    kill_at(
        dir.path(),
        "interrupted_marker_repair_can_undo_other_docs_on_reopen",
        "repair",
    );
    assert!(store.read(&simple).unwrap().is_none());
    // Rollback returns to the actual pre-operation state, which had no marker.
    assert!(matches!(
        Store::open(dir.path()),
        Err(StoreError::NotAStore(_))
    ));
    assert_eq!(
        store.read(&simple).unwrap().unwrap().0,
        Workflow::simple().to_bytes()
    );
    assert!(store.read(&config).unwrap().is_none());
    assert_eq!(fs::read(journal).unwrap(), before);
    assert!(!store.state_dir().join("operation.json").exists());
}

#[cfg(unix)]
#[test]
fn deleted_inode_edited_through_open_descriptor_survives_two_kills() {
    use std::os::unix::fs::MetadataExt;

    const TEST: &str = "deleted_inode_edited_through_open_descriptor_survives_two_kills";
    let paths = [
        DocPath::workflow("simple").unwrap(),
        DocPath::events(&"00000000000000000000000001".parse().unwrap()),
        DocPath::events(&"00000000000000000000000002".parse().unwrap()),
        DocPath::events(&"00000000000000000000000003".parse().unwrap()),
    ];
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        if std::env::var(MODE).unwrap() == "undo" {
            RENAMES.set(1);
        }
        let writer = Store::open(Path::new(&dir)).unwrap();
        let deletes: Vec<_> = paths
            .iter()
            .map(|p| BatchDoc {
                path: p.clone(),
                expected: Some(writer.read(p).unwrap().unwrap().1),
                action: BatchAction::Delete,
            })
            .collect();
        RENAMES.set(3);
        writer.apply_batch(None, &deletes, "aborted").unwrap();
        panic!("missed interruption");
    }

    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    let original = b"prior event\xff\n";
    for path in &paths[1..] {
        store
            .write(path, original, Expect::Absent, "setup")
            .unwrap();
    }
    let head = store.plan_head().unwrap();
    let journal = store.state_dir().join("changes.jsonl");
    let prefix = fs::read(&journal).unwrap();
    let edited = store.dir().join(paths[2].as_str());
    let mut editor = File::options().write(true).open(&edited).unwrap();
    kill_at(dir.path(), TEST, "install");
    assert!(
        paths[..3]
            .iter()
            .all(|p| !store.dir().join(p.as_str()).exists())
    );
    let saved = b"saved through editor fd\xff\n";
    editor.set_len(0).unwrap();
    editor.write_all(saved).unwrap();
    editor.sync_all().unwrap();
    let replacement = b"independently recreated\n";
    fs::write(store.dir().join(paths[1].as_str()), replacement).unwrap();

    kill_at(dir.path(), TEST, "undo");
    assert_eq!(
        fs::metadata(&edited).unwrap().ino(),
        editor.metadata().unwrap().ino()
    );
    assert_eq!(fs::read(&journal).unwrap(), prefix);
    let recovered = Store::open(dir.path()).unwrap();
    assert_eq!(
        recovered.read(&paths[0]).unwrap().unwrap().0,
        Workflow::simple().to_bytes()
    );
    for (p, bytes) in paths[1..]
        .iter()
        .zip([replacement.as_slice(), saved, original])
    {
        assert_eq!(recovered.read(p).unwrap().unwrap().0, bytes);
    }
    let journal_bytes = fs::read(&journal).unwrap();
    let tail = journal_bytes.strip_prefix(prefix.as_slice()).unwrap();
    let changes: Vec<super::Change> = serde_json::Deserializer::from_slice(tail)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(changes.len(), 2);
    for (i, (change, bytes)) in changes
        .iter()
        .zip([replacement.as_slice(), saved])
        .enumerate()
    {
        assert_eq!(change.seq, head + i as u64 + 1);
        assert_eq!(change.actor, ACTOR_FS);
        assert_eq!(change.path, paths[i + 1]);
        assert_eq!(change.hash, Some(Hash::of(bytes)));
    }
    let next = store
        .write(
            &paths[2],
            b"continued\n",
            Expect::Hash(Hash::of(saved)),
            "next",
        )
        .unwrap();
    assert_eq!(next.seq, head + 3);
    assert!(recovered.reconcile().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn batch_rechecks_live_names_and_parent_types_during_install_and_undo() {
    const TEST: &str = "batch_rechecks_live_names_and_parent_types_during_install_and_undo";
    let mut docs = crash_plan();
    // Reverse undo restores the last log before reaching the one the editor renames.
    docs.truncate(2);
    let other_log = DocPath::events(&"00000000000000000000000002".parse().unwrap());
    docs.push(BatchDoc {
        path: other_log,
        expected: None,
        action: BatchAction::Write(b"other".to_vec()),
    });
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let mode = std::env::var(MODE).unwrap();
        if mode == "undo" {
            RENAMES.set(1);
            Store::open(Path::new(&dir)).unwrap();
            return;
        }
        let writer = Store::open(Path::new(&dir)).unwrap();
        if mode == "install-all" {
            RENAMES.set(docs.len());
            writer.apply_batch(None, &docs, "writer").unwrap();
            panic!("missed provisional installation");
        }
        RENAMES.set(1);
        let error = writer.apply_batch(None, &docs, "writer").unwrap_err();
        if mode == "symlink" {
            assert!(matches!(error, StoreError::Io(_)));
        } else {
            assert!(
                matches!(error, StoreError::Stale { path, current: None } if path == docs[1].path)
            );
        }
        return;
    }

    for undo in [false, true] {
        for rename in ["leaf", "parent", "replacement", "symlink"] {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::init(dir.path(), "test").unwrap();
            let before = b"prior\xff\n";
            let log = store.dir().join(docs[1].path.as_str());
            store
                .write(&docs[1].path, before, Expect::Absent, "setup")
                .unwrap();
            if undo {
                kill_at(dir.path(), TEST, "install-all");
            }
            let mut child = paused_writer(dir.path(), TEST, if undo { "undo" } else { rename });
            let parked = store.dir().join("parked");
            let parent = log.parent().unwrap();
            let name = log.file_name().unwrap();
            let bytes = fs::read(&log).unwrap();
            let external = match rename {
                "leaf" => {
                    fs::rename(&log, &parked).unwrap();
                    let alias = parent.join(name.to_ascii_uppercase());
                    fs::rename(&parked, &alias).unwrap();
                    alias
                }
                "parent" => {
                    fs::rename(parent, &parked).unwrap();
                    let alias = store.dir().join("ITEMS");
                    fs::rename(&parked, &alias).unwrap();
                    alias.join(name)
                }
                "replacement" => {
                    fs::rename(parent, &parked).unwrap();
                    fs::create_dir(parent).unwrap();
                    let alias = parent.join(name.to_ascii_uppercase());
                    fs::write(&alias, &bytes).unwrap();
                    alias
                }
                "symlink" => {
                    fs::rename(parent, &parked).unwrap();
                    std::os::unix::fs::symlink(&parked, parent).unwrap();
                    parked.join(name)
                }
                _ => unreachable!(),
            };
            child.stdin.take().unwrap().write_all(b"+").unwrap();
            assert!(child.wait().unwrap().success(), "{rename}, undo={undo}");
            assert_eq!(fs::read(external).unwrap(), bytes);
            assert_eq!(
                store.read(&docs[0].path).unwrap().unwrap().0,
                Workflow::simple().to_bytes()
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn large_batch_counts_live_lookup_scans_on_install_and_undo() {
    use super::fsio::lookup_scans::measure;

    const N: usize = 240;
    let docs: Vec<_> = (0..N)
        .map(|i| {
            let id = format!("{i:026}").parse().unwrap();
            BatchDoc {
                path: DocPath::events(&id),
                expected: (i % 3 != 2).then(|| Hash::of(b"old")),
                action: if i % 3 == 0 {
                    BatchAction::Delete
                } else {
                    BatchAction::Write(b"new".to_vec())
                },
            }
        })
        .collect();
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let store = Store::open(Path::new(&dir)).unwrap();
        RENAMES.set(N);
        store.apply_batch(None, &docs, "interrupted").unwrap();
        panic!("missed last rename");
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(dir.path(), "test").unwrap();
    for doc in &docs {
        if doc.expected.is_some() {
            fs::write(store.dir().join(doc.path.as_str()), b"old").unwrap();
        }
    }
    store.reconcile().unwrap();
    let head = store.plan_head().unwrap();
    kill_at(
        dir.path(),
        "large_batch_counts_live_lookup_scans_on_install_and_undo",
        "install",
    );
    let undo = measure(|| assert_eq!(store.plan_head().unwrap(), head));
    let commit = measure(|| {
        let changes = store
            .apply_batch(Some(head), &docs, "retry")
            .unwrap()
            .unwrap();
        assert_eq!(changes.len(), N);
        assert_eq!(changes.last().unwrap().seq, head + N as u64);
    });
    let fs_kind = rustix::fs::statfs(store.dir()).unwrap().f_type;
    for (phase, counts) in [("undo", undo), ("commit", commit)] {
        for relative in ["items", ".noted/operation-files"] {
            let scans = counts
                .get(&store.dir().join(relative))
                .copied()
                .unwrap_or_default();
            eprintln!(
                "{phase}: {scans} name enumerations of {relative} for {N} docs (filesystem {fs_kind:#x})"
            );
            // Filesystems with unstable/unseekable directory cookies use the exact-name fallback.
            // EXT4_SUPER_MAGIC and TMPFS_MAGIC from linux/magic.h.
            if matches!(fs_kind, 0xef53 | 0x0102_1994) {
                assert!(
                    (1..=8).contains(&scans),
                    "{phase}: {scans} scans of {relative}"
                );
            }
        }
    }
}
