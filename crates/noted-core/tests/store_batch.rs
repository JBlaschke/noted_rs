//! WP-12: the compare-and-commit boundary used to plan core operations.

use std::fs;
use std::sync::{Arc, Barrier};

use noted_core::events::{self, Event, EventKind};
use noted_core::limits::MAX_DOC_BYTES;
use noted_core::store::{BatchAction, BatchDoc};
use noted_core::{DocPath, Expect, Hash, ItemId, Store, StoreError};

fn doc(path: &DocPath, before: Option<&[u8]>, action: BatchAction) -> BatchDoc {
    BatchDoc {
        path: path.clone(),
        expected: before.map(Hash::of),
        action,
    }
}

fn journal(store: &Store) -> Vec<u8> {
    fs::read(store.state_dir().join("changes.jsonl")).unwrap()
}

fn note(id: ItemId, parent: Option<ItemId>, title: &str) -> Vec<u8> {
    let parent = parent.map_or_else(String::new, |p| format!("parent = \"{p}\"\n"));
    format!("+++\nid = \"{id}\"\nkind = \"note\"\ntitle = \"{title}\"\n{parent}position = \"U\"\ncreated = \"1970-01-01T00:00:00Z\"\nupdated = \"1970-01-01T00:00:00Z\"\n+++\n").into_bytes()
}

#[test]
fn late_stale_invalid_oversized_and_check_only_reject_the_entire_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::init(tmp.path(), "test").unwrap();
    let id = ItemId::generate();
    let item = DocPath::item(&id);
    let log = DocPath::events(&id);
    let before = note(id, None, "old");
    // Unjournaled state on the first doc must not even produce an fs entry on rejection.
    fs::write(store.dir().join(item.as_str()), &before).unwrap();
    fs::write(store.dir().join(log.as_str()), b"editor\xff").unwrap();
    let saved = journal(&store);
    let change = doc(
        &item,
        Some(&before),
        BatchAction::Write(note(id, None, "changed")),
    );
    let run = |later| {
        let e = store
            .apply_batch(None, &[change.clone(), later], "test")
            .unwrap_err();
        assert_eq!(store.read(&item).unwrap().unwrap().0, before);
        assert_eq!(store.read(&log).unwrap().unwrap().0, b"editor\xff");
        assert_eq!(journal(&store), saved);
        e
    };
    for action in [
        BatchAction::Write(b"old\nnew".to_vec()),
        BatchAction::Delete,
        BatchAction::Check,
    ] {
        assert!(
            matches!(run(doc(&log,None,action)), StoreError::Stale {path,current} if path == log && current == Some(Hash::of(b"editor\xff")))
        );
    }
    assert!(matches!(
        run(doc(
            &log,
            Some(b"editor\xff"),
            BatchAction::Write(vec![0; MAX_DOC_BYTES as usize + 1])
        )),
        StoreError::TooLarge { .. }
    ));
    let other = DocPath::item(&ItemId::generate());
    assert!(
        matches!(run(doc(&other,None,BatchAction::Write(before.clone()))),StoreError::Invalid{path,..} if path == other)
    );
    assert!(matches!(run(change.clone()),StoreError::Invalid{path,..} if path == item));
    assert!(matches!(
        run(doc(&DocPath::config(), None, BatchAction::Delete)),
        StoreError::Invalid { .. }
    ));
}

#[test]
fn ordered_success_preserves_opaque_bytes_and_noops_return_prior_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::init(tmp.path(), "test").unwrap();
    let id = ItemId::generate();
    let item = DocPath::item(&id);
    let log = DocPath::events(&id);
    let (config, _) = store.read(&DocPath::config()).unwrap().unwrap();
    let bytes = note(id, None, "new");
    let prefix = b"unknown\xff";
    fs::write(store.dir().join(log.as_str()), prefix).unwrap();
    let full = events::append(prefix, &Event::new(EventKind::Created, "actor"));
    let head = store.plan_head().unwrap();
    let check = doc(&DocPath::config(), Some(&config), BatchAction::Check);
    let plans = [
        doc(&item, None, BatchAction::Write(bytes.clone())),
        check.clone(),
        doc(&log, Some(prefix), BatchAction::Write(full.clone())),
    ];
    let changes = store
        .apply_batch(Some(head), &plans, "actor")
        .unwrap()
        .unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!((&changes[0].path, changes[0].seq), (&item, head + 1));
    assert_eq!((&changes[1].path, changes[1].seq), (&log, head + 3));
    assert_eq!(store.read(&log).unwrap().unwrap().0, full);
    let absent = DocPath::workflow("missing").unwrap();
    let before = journal(&store);
    let noops = [
        doc(&item, Some(&bytes), BatchAction::Write(bytes.clone())),
        check,
        doc(&log, Some(&full), BatchAction::Write(full.clone())),
        doc(&absent, None, BatchAction::Delete),
    ];
    let got = store.apply_batch(None, &noops, "another").unwrap().unwrap();
    assert_eq!(&got[..2], changes);
    assert_eq!(got[2].seq, 0);
    assert_eq!(journal(&store), before);
    let lines: Vec<noted_core::Change> = std::str::from_utf8(&before)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(lines[head as usize + 1].hash, Some(Hash::of(prefix)));
    assert_eq!(lines[head as usize + 1].actor, "fs");
    assert!(lines.iter().enumerate().all(|(i, c)| c.seq == i as u64 + 1));
}

#[test]
fn competing_item_and_event_plans_have_one_winner() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::init(tmp.path(), "test").unwrap();
    let id = ItemId::generate();
    let item = DocPath::item(&id);
    let log = DocPath::events(&id);
    let before = note(id, None, "initial");
    store
        .write(&item, &before, Expect::Absent, "setup")
        .unwrap();
    let gate = Arc::new(Barrier::new(2));
    let head = store.plan_head().unwrap();
    let results = std::thread::scope(|s| {
        ["one", "two"]
            .map(|actor| {
                let writer = Store::open(tmp.path()).unwrap();
                let gate = gate.clone();
                let batch = [
                    doc(
                        &item,
                        Some(&before),
                        BatchAction::Write(note(id, None, actor)),
                    ),
                    doc(
                        &log,
                        None,
                        BatchAction::Write(
                            Event::new(EventKind::Created, actor).to_line().into_bytes(),
                        ),
                    ),
                ];
                s.spawn(move || {
                    gate.wait();
                    writer.apply_batch(None, &batch, actor)
                })
            })
            .map(|t| t.join().unwrap())
    });
    assert_eq!(
        results.iter().filter(|r| matches!(r, Ok(Some(_)))).count(),
        1
    );
    let (bytes, current) = store.read(&item).unwrap().unwrap();
    assert!(results.iter().any(
        |r| matches!(r,Err(StoreError::Stale{path,current:Some(h)}) if path==&item && *h==current)
    ));
    let winner = events::parse(&store.read(&log).unwrap().unwrap().0);
    assert_eq!(winner.len(), 1);
    assert_eq!(bytes, note(id, None, &winner[0].actor));
    assert_eq!(store.plan_head().unwrap(), head + 2);
}

#[test]
fn tree_guard_replans_for_an_unobserved_new_child_but_keeps_explicit_stale_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::init(tmp.path(), "test").unwrap();
    let writer = Store::open(tmp.path()).unwrap();
    let id = ItemId::generate();
    let parent = DocPath::item(&id);
    let before = note(id, None, "parent");
    store
        .write(&parent, &before, Expect::Absent, "setup")
        .unwrap();
    let head = store.plan_head().unwrap();
    let child = ItemId::generate();
    writer
        .write(
            &DocPath::item(&child),
            &note(child, Some(id), "child"),
            Expect::Absent,
            "writer",
        )
        .unwrap();
    let observed = journal(&store);
    let plan = [doc(&parent, Some(&before), BatchAction::Delete)];
    assert_eq!(
        store.apply_batch(Some(head), &plan, "planner").unwrap(),
        None
    );
    assert_eq!(journal(&store), observed);
    let changed = note(id, None, "edited");
    writer
        .write(&parent, &changed, Expect::Any, "writer")
        .unwrap();
    assert!(
        matches!(store.apply_batch(Some(head), &plan,"planner"),Err(StoreError::Stale {path,current}) if path==parent && current==Some(Hash::of(&changed)))
    );
}

#[test]
fn late_stale_descendant_preserves_the_whole_subtree_and_its_logs() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::init(tmp.path(), "test").unwrap();
    let root = ItemId::generate();
    let child = ItemId::generate();
    let old_child = note(child, Some(root), "child");
    let docs = [
        (DocPath::item(&root), note(root, None, "root")),
        (DocPath::events(&root), b"root log\xff".to_vec()),
        (DocPath::events(&child), b"child log".to_vec()),
        (DocPath::item(&child), old_child.clone()),
    ];
    let deletes: Vec<_> = docs
        .iter()
        .map(|(p, b)| {
            store.write(p, b, Expect::Absent, "setup").unwrap();
            doc(p, Some(b), BatchAction::Delete)
        })
        .collect();
    let head = store.plan_head().unwrap();
    let edited = note(child, Some(root), "later");
    store
        .write(
            &docs[3].0,
            &edited,
            Expect::Hash(Hash::of(&old_child)),
            "editor",
        )
        .unwrap();
    let before = journal(&store);
    assert!(
        matches!(store.apply_batch(Some(head), &deletes, "delete"), Err(StoreError::Stale {path, current}) if path == docs[3].0 && current == Some(Hash::of(&edited)))
    );
    assert_eq!(journal(&store), before);
    for (path, bytes) in &docs[..3] {
        assert_eq!(&store.read(path).unwrap().unwrap().0, bytes);
    }
    assert_eq!(store.read(&docs[3].0).unwrap().unwrap().0, edited);
}

#[test]
fn competing_processes_cannot_move_two_roots_under_each_other() {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    const CHILD_DIR: &str = "NOTED_WP12_MOVE_DIR";
    let a: ItemId = "00000000000000000000000001".parse().unwrap();
    let b: ItemId = "00000000000000000000000002".parse().unwrap();
    // Distinct write sets. A path-only CAS would allow both independent moves.
    let plan = |store: &Store, child, parent| {
        let head = store.plan_head().unwrap();
        for id in [child, parent] {
            assert_eq!(
                store.read(&DocPath::item(&id)).unwrap().unwrap().0,
                note(id, None, "root")
            );
        }
        (
            head,
            [
                doc(
                    &DocPath::item(&child),
                    Some(&note(child, None, "root")),
                    BatchAction::Write(note(child, Some(parent), "root")),
                ),
                doc(
                    &DocPath::events(&child),
                    None,
                    BatchAction::Write(b"moved\n".to_vec()),
                ),
            ],
        )
    };
    if let Some(dir) = std::env::var_os(CHILD_DIR) {
        let writer = Store::open(std::path::Path::new(&dir)).unwrap();
        let (head, batch) = plan(&writer, b, a);
        fs::write(writer.dir().join("move.ready"), b"").unwrap();
        std::io::stdin().read_exact(&mut [0]).unwrap();
        writer.apply_batch(Some(head), &batch, "second").unwrap();
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::init(tmp.path(), "test").unwrap();
    for id in [a, b] {
        store
            .write(
                &DocPath::item(&id),
                &note(id, None, "root"),
                Expect::Absent,
                "setup",
            )
            .unwrap();
    }
    let (head, batch) = plan(&store, a, b);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "competing_processes_cannot_move_two_roots_under_each_other",
        ])
        .env(CHILD_DIR, tmp.path())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !tmp.path().join("move.ready").exists() {
        assert!(
            Instant::now() < deadline,
            "second planner did not reach the barrier"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    child.stdin.take().unwrap().write_all(b"+").unwrap();
    let first_won = store
        .apply_batch(Some(head), &batch, "first")
        .unwrap()
        .is_some();
    assert!(child.wait().unwrap().success());
    let (moved, root) = if first_won { (a, b) } else { (b, a) };
    assert_eq!(
        store.read(&DocPath::item(&moved)).unwrap().unwrap().0,
        note(moved, Some(root), "root")
    );
    assert_eq!(
        store.read(&DocPath::item(&root)).unwrap().unwrap().0,
        note(root, None, "root")
    );
    assert!(store.read(&DocPath::events(&root)).unwrap().is_none());
    assert_eq!(
        store.read(&DocPath::events(&moved)).unwrap().unwrap().0,
        b"moved\n"
    );
    assert_eq!(store.plan_head().unwrap(), head + 2);
}
