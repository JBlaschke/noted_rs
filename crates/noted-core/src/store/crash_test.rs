//! Kill a real writer at the boundary between replacement and journal append. The pause is
//! compiled only into the unit-test binary and armed only on the child test's thread.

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
    for mode in ["rollback", "edited", "journal"] {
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
        if mode != "rollback" {
            fs::write(store.dir().join(log.as_str()), b"outside edit").unwrap();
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
