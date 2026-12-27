//! WP-174a: what the store's file watcher watches (`DESIGN.md` §5.3 "store", `repositories.md`
//! §5.1a): the root without recursion and `items/`, `workflows/` and `blobs/` with it, nothing
//! under `.noted/`. These tests go through `Store::subscribe`, the only public way in; the plan
//! and the path rule themselves are unit tests in `src/store/watch.rs`.
//!
//! A change reaches a subscriber through the watcher (about a quarter of a second) or, when no
//! event came, through the periodic scan every `WATCH_RESCAN_INTERVAL`; where the platform gives
//! no watcher at all, the scan runs every `RECONCILE_DEBOUNCE` instead. The cases that follow a
//! directory made later wait less than the first interval, so a directory that is never armed
//! fails them. That the worker is woken by an event, and by which paths, is shown by the unit
//! tests of `src/store/watch.rs`, which read the wake channel of a real watcher.

#![forbid(unsafe_code)]

use std::fs;
#[cfg(target_os = "linux")]
use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::{Duration, Instant};

use noted_core::limits::WATCH_RESCAN_INTERVAL;
use noted_core::{Change, DocPath, ItemId, Store, Workflow};
use tempfile::{TempDir, tempdir};

/// Every test makes a store with a watcher; one at a time keeps the timings and the Linux count
/// of watches to the store of the test that runs.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Shorter than the periodic scan of a store that has a watcher.
const BY_THE_WATCHER: Duration = Duration::from_secs(3);
const NO_CHANGE_FOR: Duration = Duration::from_secs(2);

fn serial() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn new_store() -> (TempDir, Store) {
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "watch").unwrap();
    for name in ["items", "workflows", "blobs"] {
        fs::create_dir_all(store.dir().join(name)).unwrap();
    }
    (dir, store)
}

/// Waits until the first scan after `subscribe` is over.
fn settle() {
    thread::sleep(Duration::from_millis(800));
}

fn item_doc(n: u128) -> DocPath {
    DocPath::item(&ItemId::from_parts(1_700_000_000_000, n))
}

fn write_doc(store: &Store, doc: &DocPath, bytes: &[u8]) {
    let target = store.dir().join(doc.as_str());
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, bytes).unwrap();
}

fn arrives_within(rx: &Receiver<Change>, limit: Duration, doc: &DocPath) -> Duration {
    let start = Instant::now();
    loop {
        let left = limit.saturating_sub(start.elapsed());
        let change = rx
            .recv_timeout(left)
            .unwrap_or_else(|_| panic!("no change for {doc} within {limit:?}"));
        if change.path == *doc {
            assert_eq!(change.actor, "fs");
            return start.elapsed();
        }
    }
}

#[test]
fn a_write_under_items_reaches_a_subscriber_within_a_few_seconds() {
    let _guard = serial();
    let (_dir, store) = new_store();
    let rx = store.subscribe();
    settle();
    let doc = item_doc(1);
    write_doc(&store, &doc, b"written by another program");
    let took = arrives_within(&rx, BY_THE_WATCHER, &doc);
    assert!(took < WATCH_RESCAN_INTERVAL, "{took:?}");
}

#[test]
fn a_change_to_noted_toml_is_seen_through_the_root_watch() {
    let _guard = serial();
    let (_dir, store) = new_store();
    let rx = store.subscribe();
    settle();
    let config = DocPath::config();
    let target = store.dir().join(config.as_str());
    let mut text = fs::read(&target).unwrap();
    text.extend_from_slice(b"\n# edited by another program\n");
    fs::write(&target, text).unwrap();
    arrives_within(&rx, BY_THE_WATCHER, &config);
}

#[test]
fn files_and_directories_made_under_noted_repos_deliver_no_change() {
    let _guard = serial();
    let (_dir, store) = new_store();
    let rx = store.subscribe();
    settle();
    let objects = store.dir().join(".noted/repos/ITEM-abc123/.git/objects");
    for n in 0..200 {
        let sub = objects.join(format!("{n:03}"));
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("object"), b"not store data").unwrap();
    }
    fs::write(
        store.dir().join(".noted/repos/ITEM-abc123/.git/HEAD"),
        b"ref: refs/heads/main\n",
    )
    .unwrap();
    assert!(
        rx.recv_timeout(NO_CHANGE_FOR).is_err(),
        "a change under .noted/repos/ was delivered"
    );
    // The watcher still works afterwards.
    let doc = item_doc(2);
    write_doc(&store, &doc, b"after the clone");
    arrives_within(&rx, BY_THE_WATCHER, &doc);
}

#[test]
fn a_workflows_directory_made_after_the_start_is_watched() {
    let _guard = serial();
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "watch").unwrap();
    for name in ["items", "blobs"] {
        fs::create_dir_all(store.dir().join(name)).unwrap();
    }
    let _ = fs::remove_dir_all(store.dir().join("workflows"));
    let rx = store.subscribe();
    settle();
    let first = DocPath::workflow("first").unwrap();
    write_doc(&store, &first, &Workflow::simple().to_bytes());
    arrives_within(&rx, BY_THE_WATCHER, &first);
    // The scan that followed the new directory has armed it; the next write is its own event.
    settle();
    let second = DocPath::workflow("second").unwrap();
    write_doc(&store, &second, &Workflow::simple().to_bytes());
    let took = arrives_within(&rx, BY_THE_WATCHER, &second);
    assert!(took < WATCH_RESCAN_INTERVAL, "{took:?}");
}

/// R174a-W1: a doc directory that is deleted and made again, or moved away and back, within one
/// debounce. On ext4 and XFS the new one often has the inode of the old one, and inotify drops
/// the watch of a directory that goes away; the root watch does not recurse, so only the events
/// that name the directory can make the worker watch it again. The write that follows must reach
/// the subscriber before the periodic scan would find it. (On macOS the watch is by path and
/// this passes either way; it is the Linux CI that this case is written for.)
#[test]
fn a_doc_directory_replaced_while_subscribed_is_watched_again() {
    let _guard = serial();
    let (_dir, store) = new_store();
    let rx = store.subscribe();
    settle();
    let items = store.dir().join("items");

    fs::remove_dir_all(&items).unwrap();
    fs::create_dir(&items).unwrap();
    // The scan that the events lead to has watched the new directory; the next write is its own
    // event.
    settle();
    let first = item_doc(3);
    write_doc(&store, &first, b"after rm and mkdir");
    let took = arrives_within(&rx, BY_THE_WATCHER, &first);
    assert!(took < WATCH_RESCAN_INTERVAL, "{took:?}");

    let away = store.dir().join("items-away");
    fs::rename(&items, &away).unwrap();
    fs::rename(&away, &items).unwrap();
    settle();
    let second = item_doc(4);
    write_doc(&store, &second, b"after a move away and back");
    let took = arrives_within(&rx, BY_THE_WATCHER, &second);
    assert!(took < WATCH_RESCAN_INTERVAL, "{took:?}");
}

#[cfg(target_os = "linux")]
fn inotify_watches() -> usize {
    let mut count = 0;
    for entry in fs::read_dir("/proc/self/fdinfo").unwrap().flatten() {
        if let Ok(text) = fs::read_to_string(entry.path()) {
            count += text
                .lines()
                .filter(|line| line.starts_with("inotify wd:"))
                .count();
        }
    }
    count
}

#[cfg(target_os = "linux")]
fn make_directories(parent: &Path, count: usize) {
    for n in 0..count {
        fs::create_dir_all(parent.join(format!("d{n:03}/e"))).unwrap();
    }
}

/// Linux only: the cost of a clone is nothing, and the cost of the docs is one watch a directory.
/// Not run on macOS (FSEvents has no such count); the report says so.
#[cfg(target_os = "linux")]
#[test]
fn directories_under_noted_repos_cost_no_inotify_watch_and_those_under_items_do() {
    let _guard = serial();
    let (_dir, store) = new_store();
    let _rx = store.subscribe();
    // Let the watchers of earlier tests end (they stop within a debounce of their store's drop).
    thread::sleep(Duration::from_millis(1500));
    let before = inotify_watches();
    assert!(
        before >= 4,
        "the root, items, workflows and blobs: {before}"
    );

    make_directories(
        &store.dir().join(".noted/repos/ITEM-abc123/.git/objects"),
        100,
    );
    thread::sleep(Duration::from_millis(1500));
    let after_clone = inotify_watches();
    assert!(
        after_clone <= before,
        "200 directories under .noted/repos grew the watches from {before} to {after_clone}"
    );

    make_directories(&store.dir().join("items"), 10);
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let now = inotify_watches();
        if now >= after_clone + 20 {
            break;
        }
        assert!(
            Instant::now() < until,
            "20 directories under items/ grew the watches from {after_clone} to {now}"
        );
        thread::sleep(Duration::from_millis(100));
    }
}
