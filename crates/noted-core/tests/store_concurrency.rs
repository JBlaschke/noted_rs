//! WP-12: separate store handles, independent processes and live subscribers.

use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Barrier, mpsc::Receiver};
use std::thread;
use std::time::{Duration, Instant};

use noted_core::{Change, DocPath, Expect, Hash, Store, StoreError, Workflow};
use tempfile::tempdir;

const TIMEOUT: Duration = Duration::from_secs(10);

fn path(slug: &str) -> DocPath {
    DocPath::workflow(slug).unwrap()
}

fn write_from(store: &Store, actor: &str) {
    let bytes = Workflow::simple().to_bytes();
    let own = path(actor);
    store.write(&own, &bytes, Expect::Absent, actor).unwrap();
    let mut changed = bytes.clone();
    changed.extend_from_slice(b"\n# revision two\n");
    store
        .write(&own, &changed, Expect::Hash(Hash::of(&bytes)), actor)
        .unwrap();
    // All writers target both paths. There is just one create and one successful CAS.
    store
        .write(&path("identical"), &bytes, Expect::Any, actor)
        .unwrap();
    match store.write(
        &path("claim"),
        &changed,
        Expect::Hash(Hash::of(&bytes)),
        actor,
    ) {
        Ok(c) => assert_eq!(c.hash, Some(Hash::of(&changed))),
        Err(StoreError::Stale { current, .. }) => assert_eq!(current, Some(Hash::of(&changed))),
        other => panic!("unexpected CAS result: {other:?}"),
    }
}

// This entry point is invoked in separate test-binary processes, using stdin as a start gate.
#[test]
fn child_writer() {
    let Some(dir) = std::env::var_os("NOTED_WP12_CHILD_DIR") else {
        return;
    };
    let actor = std::env::var("NOTED_WP12_CHILD_ACTOR").unwrap();
    let store = Store::open(Path::new(&dir)).unwrap();
    fs::write(store.dir().join(format!("{actor}.ready")), b"").unwrap();
    std::io::stdin().read_exact(&mut [0]).unwrap();
    write_from(&store, &actor);
}

fn spawn(store: &Store, actor: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_writer"])
        .env("NOTED_WP12_CHILD_DIR", store.dir())
        .env("NOTED_WP12_CHILD_ACTOR", actor)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

fn finish(mut child: Child) {
    let until = Instant::now() + TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "{status}");
            return;
        }
        if Instant::now() >= until {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("child writer timed out");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn receive(rx: &Receiver<Change>) -> Change {
    rx.recv_timeout(TIMEOUT).expect("live store change")
}

#[test]
fn eight_threads_two_processes_gap_free_and_live_delivery() {
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "writers").unwrap();
    store
        .write(
            &path("claim"),
            &Workflow::simple().to_bytes(),
            Expect::Absent,
            "setup",
        )
        .unwrap();
    let start = store.head_seq();
    // No further calls to this store handle before reception: cross-process delivery must be live.
    let subscriber = store.subscribe();
    let mut children: Vec<_> = ["process-a", "process-b"]
        .map(|a| spawn(&store, a))
        .into_iter()
        .collect();
    let until = Instant::now() + TIMEOUT;
    for actor in ["process-a", "process-b"] {
        while !dir.path().join(format!("{actor}.ready")).exists() {
            assert!(Instant::now() < until, "{actor} did not open its store");
            thread::sleep(Duration::from_millis(10));
        }
    }
    let gate = Arc::new(Barrier::new(9));
    thread::scope(|s| {
        for i in 0..8 {
            let writer = Store::open(dir.path()).unwrap();
            let gate = gate.clone();
            s.spawn(move || {
                gate.wait();
                write_from(&writer, &format!("thread-{i}"));
            });
        }
        for child in &mut children {
            child.stdin.take().unwrap().write_all(b"+").unwrap();
        }
        gate.wait();
    });
    for child in children {
        finish(child);
    }
    let received: Vec<_> = (0..22).map(|_| receive(&subscriber)).collect();
    let on_disk: Vec<Change> = fs::read_to_string(store.state_dir().join("changes.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        on_disk
            .iter()
            .enumerate()
            .all(|(i, c)| c.seq == (i + 1) as u64)
    );
    assert_eq!(received, on_disk[start as usize..]);
    assert_eq!(store.head_seq(), start + 22);
    for actor in ["process-a", "process-b"]
        .into_iter()
        .map(str::to_owned)
        .chain((0..8).map(|i| format!("thread-{i}")))
    {
        let own: Vec<_> = received.iter().filter(|c| c.path == path(&actor)).collect();
        assert_eq!(own.len(), 2);
        assert!(own.iter().all(|c| c.actor == actor));
        assert_ne!(own[0].hash, own[1].hash);
    }
    assert_eq!(
        received
            .iter()
            .filter(|c| c.path == path("identical"))
            .count(),
        1
    );
    assert_eq!(
        received.iter().filter(|c| c.path == path("claim")).count(),
        1
    );
    assert!(!received.iter().any(|c| c.actor == "fs"));
    assert!(store.reconcile().unwrap().is_empty());
}

#[test]
fn subscriptions_deliver_local_then_external_edit_and_deletion() {
    let dir = tempdir().unwrap();
    let store = Store::init(dir.path(), "editors").unwrap();
    let rx = store.subscribe();
    let doc = path("watched");
    let first = store
        .write(
            &doc,
            &Workflow::simple().to_bytes(),
            Expect::Absent,
            "client",
        )
        .unwrap();
    assert_eq!(receive(&rx), first);
    // Subscribing another receiver must neither replay history nor steal from the first.
    let second = store.clone().subscribe();
    let target = dir.path().join(doc.as_str());
    fs::write(&target, b"unedited by noted").unwrap();
    let modified = receive(&second);
    assert_eq!(receive(&rx), modified);
    assert_eq!(modified.path, doc);
    assert_eq!(modified.hash, Some(Hash::of(b"unedited by noted")));
    assert_eq!(modified.actor, "fs");
    assert_eq!(modified.seq, first.seq + 1);
    fs::remove_file(&target).unwrap();
    let deleted = receive(&rx);
    assert_eq!(receive(&second), deleted);
    assert_eq!(
        (
            deleted.path,
            deleted.hash,
            deleted.actor.as_str(),
            deleted.seq
        ),
        (doc, None, "fs", modified.seq + 1)
    );
}
