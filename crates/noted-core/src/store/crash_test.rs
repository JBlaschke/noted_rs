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

use super::{ACTOR_FS, Expect, Store};
use crate::{DocPath, Hash, Workflow};

thread_local! { static PAUSE: Cell<bool> = const { Cell::new(false) }; }
const READY: &str = "document replaced while locked";

pub(super) fn after_replace() {
    if PAUSE.get() {
        let mut out = io::stdout().lock();
        writeln!(out, "\n{READY}").unwrap();
        out.flush().unwrap();
        // A live parent keeps stdin open until it kills us; parent exit closes the pipe.
        let _ = io::stdin().read_exact(&mut [0]);
        panic!("the parent released the writer without killing it");
    }
}

#[test]
fn killed_writer_releases_lock_and_reopen_repairs_rename() {
    const CHILD_DIR: &str = "NOTED_WP12_CRASH_TEST_CHILD_DIR";
    let doc = DocPath::workflow("simple").unwrap();
    let bytes = [Workflow::simple().to_bytes().as_slice(), b"# changed\n"].concat();
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let writer = Store::open(Path::new(&dir)).unwrap();
        let (_, hash) = writer.read(&doc).unwrap().unwrap();
        PAUSE.set(true);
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
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "store::crash_test::killed_writer_releases_lock_and_reopen_repairs_rename",
            "--nocapture",
        ])
        .env(CHILD_DIR, dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let pipe = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line == READY {
                let _ = tx.send(());
                break;
            }
        }
    });
    let ready = rx.recv_timeout(Duration::from_secs(10));
    let held = fs4::FileExt::try_lock(&lock);
    let replaced = fs::read(dir.path().join(doc.as_str()));
    let unappended = fs::read(&journal);
    child.kill().unwrap();
    let exit = child.wait().unwrap();
    pipe.join().unwrap();
    ready.expect("writer reached the rename-before-append boundary");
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
