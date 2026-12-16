use noted_core::{
    events::{self, EventKind},
    hash::Hash,
    id::ItemId,
    index::Index,
    item::Kind,
    limits::MAX_DOC_BYTES,
    ops::*,
    path::DocPath,
    store::{Expect, Store},
    todo::{StageStatus, TodoState},
    workflow::Workflow,
};
use proptest::prelude::*;
use std::{fs, path::Path};

const ACTOR: &str = "tester";

fn copy(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir(&dest).unwrap();
            copy(&entry.path(), &dest);
        } else {
            fs::copy(entry.path(), dest).unwrap();
        }
    }
}
fn fixture() -> (tempfile::TempDir, Store, Index) {
    let dir = tempfile::tempdir().unwrap();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-basic"),
        dir.path(),
    );
    let store = Store::open(dir.path()).unwrap();
    let index = Index::build(&store).unwrap();
    (dir, store, index)
}
fn snapshot(s: &Store) -> (Vec<(DocPath, Hash)>, Vec<u8>) {
    (
        s.list().unwrap(),
        fs::read(s.state_dir().join("changes.jsonl")).unwrap(),
    )
}
fn rejected<T>(s: &Store, op: impl FnOnce() -> Result<T, OpError>) -> OpError {
    let before = snapshot(s);
    let error = op().err().expect("rejected");
    assert_eq!(snapshot(s), before);
    error
}
fn log(s: &Store, id: &ItemId) -> Vec<u8> {
    s.read(&DocPath::events(id)).unwrap().unwrap().0
}

#[test]
fn editor_preserves_whole_draft_and_appends_semantic_events() {
    let (_dir, s, i) = fixture();
    let id = i.roots()[2];
    let parent = i.roots()[0];
    let (mut draft, expected) = load_item(&s, &id).unwrap();
    draft.parent = Some(parent);
    draft.position = "A0".parse().unwrap();
    draft.tags = vec!["x".into()];
    draft.body = "\r\n+++\nexact\0body".into();
    draft.extra.insert("editor".into(), 42.into());
    let todo = draft.todo.as_mut().unwrap();
    todo.stages[0].status = StageStatus::Done;
    todo.stages[0].note = Some("stage note".into());
    todo.stages[0].extra.insert("color".into(), "green".into());
    let mut added = noted_core::todo::Stage::new("extra");
    added.status = StageStatus::Skipped;
    todo.stages.insert(0, added);
    draft.resources[0].archive = Some(Hash::of(b"edited archive"));
    draft.resources[0]
        .extra
        .insert("retained".into(), true.into());
    let bytes = String::from_utf8(draft.to_bytes())
        .unwrap()
        .replace("tags = [\"x\"]", "tags = [\"x\", \"a\", \"x\"]");
    s.write(&DocPath::events(&id), b"opaque\xff", Expect::Any, ACTOR)
        .unwrap();
    let change = save_edited_item(&s, &id, bytes.as_bytes(), expected, ACTOR)
        .unwrap()
        .expect("changed draft");
    let (saved, hash) = load_item(&s, &id).unwrap();
    assert_eq!(change.hash, Some(hash));
    draft.tags.push("a".into());
    draft.updated = saved.updated;
    draft.normalize();
    assert_eq!(saved, draft);
    let history = log(&s, &id);
    assert!(history.starts_with(b"opaque\xff\n"));
    let records = events::parse(&history);
    assert_eq!(records.len(), 5);
    assert!(
        matches!(&records[0].kind,EventKind::Stage{stage,from:StageStatus::NotStarted,to:StageStatus::Done} if stage==&saved.todo.as_ref().unwrap().stages[1].id)
    );
    assert!(matches!(
        records[1].kind,
        EventKind::State {
            from: TodoState::Open,
            to: TodoState::Done
        }
    ));
    assert!(matches!(records[2].kind,EventKind::Moved{parent:p} if p==Some(parent)));
    assert!(
        matches!(&records[3].kind,EventKind::Archived{resource} if resource==&saved.resources[0].id)
    );
    assert!(
        matches!(&records[4].kind, EventKind::Labels { added, removed } if added == &["a", "x"] && removed == &["reading", "slurm"])
    );
    assert!(
        records
            .iter()
            .all(|e| e.at == saved.updated && e.actor == ACTOR)
    );
    draft.title = "new title".into();
    draft.extra.remove("editor");
    draft.body.clear();
    save_edited_item(&s, &id, &draft.to_bytes(), hash, ACTOR).unwrap();
    assert_eq!(log(&s, &id), history);
}

#[test]
fn unchanged_editor_save_leaves_even_unreconciled_bytes_and_journal_alone() {
    let (_dir, s, i) = fixture();
    let id = i.roots()[0];
    let path = DocPath::item(&id);
    let (bytes, hash) = s.read(&path).unwrap().unwrap();
    let before = snapshot(&s);
    let change = save_edited_item(&s, &id, &bytes, hash, ACTOR).unwrap();
    assert_eq!(change, None);
    assert_eq!(snapshot(&s), before);
    let bytes = [b"\xef\xbb\xbf".as_slice(), &bytes].concat();
    fs::write(s.dir().join(path.as_str()), &bytes).unwrap();
    let hash = Hash::of(&bytes);
    let before = snapshot(&s);
    let change = save_edited_item(&s, &id, &bytes, hash, ACTOR).unwrap();
    assert_eq!(change, None);
    assert_eq!(s.read(&path).unwrap().unwrap().0, bytes);
    assert_eq!(snapshot(&s), before);
}

#[test]
fn editor_refuses_malformed_invalid_stale_and_cyclic_drafts_without_writing() {
    let (_dir, s, i) = fixture();
    let id = i.roots()[0];
    let (mut item, hash) = load_item(&s, &id).unwrap();
    let original = item.to_bytes();
    assert!(matches!(
        rejected(&s, || save_edited_item(&s, &id, b"garbage", hash, ACTOR)),
        OpError::Invalid(_)
    ));
    item.id = i.roots()[1];
    assert!(matches!(
        rejected(&s, || save_edited_item(
            &s,
            &id,
            &item.to_bytes(),
            hash,
            ACTOR
        )),
        OpError::Invalid(_)
    ));
    item.id = id;
    item.parent = Some(i.children(&id)[0]);
    assert!(matches!(
        rejected(&s, || save_edited_item(
            &s,
            &id,
            &item.to_bytes(),
            hash,
            ACTOR
        )),
        OpError::Cycle { .. }
    ));
    item.parent = Some(ItemId::generate());
    assert!(matches!(
        rejected(&s, || save_edited_item(
            &s,
            &id,
            &item.to_bytes(),
            hash,
            ACTOR
        )),
        OpError::NotFound(_)
    ));
    item.parent = None;
    item.title.clear();
    assert!(matches!(
        rejected(&s, || save_edited_item(
            &s,
            &id,
            &item.to_bytes(),
            hash,
            ACTOR
        )),
        OpError::Invalid(_)
    ));
    item.title = "first editor".into();
    let edited = item.to_bytes();
    save_edited_item(&s, &id, &edited, hash, ACTOR).unwrap();
    for stale in [&original, &edited] {
        assert!(rejected(&s, || save_edited_item(&s, &id, stale, hash, ACTOR)).is_stale());
    }
}

#[test]
fn creation_copies_workflow_and_edits_preserve_body_and_opaque_history() {
    let (_dir, s, i) = fixture();
    let body = "line\r\n\0end";
    let (id, c) = create_item(
        &s,
        &i,
        NewItem {
            title: "new".into(),
            kind: Kind::Todo,
            body: body.into(),
            ..Default::default()
        },
        ACTOR,
    )
    .unwrap();
    let (item, h) = load_item(&s, &id).unwrap();
    assert_eq!(Some(h), c.hash);
    assert_eq!(item.todo.unwrap().stages.len(), 1);
    assert!(matches!(
        events::parse(&log(&s, &id))[0].kind,
        EventKind::Created
    ));
    s.write(&DocPath::events(&id), b"opaque\xff", Expect::Any, ACTOR)
        .unwrap();
    let stage = load_item(&s, &id).unwrap().0.todo.unwrap().stages[0]
        .id
        .clone();
    set_stage(&s, &id, &stage, StageStatus::Done, Expect::Hash(h), ACTOR).unwrap();
    let history = log(&s, &id);
    assert!(history.starts_with(b"opaque\xff\n"));
    assert!(
        matches!(events::parse(&history).as_slice(),[a,b] if matches!(a.kind,EventKind::Stage{..}) && matches!(b.kind,EventKind::State{to:TodoState::Done,..}))
    );
    set_cancelled(&s, &id, true, Expect::Any, ACTOR).unwrap();
    set_cancelled(&s, &id, false, Expect::Any, ACTOR).unwrap();
    let (item, _) = load_item(&s, &id).unwrap();
    assert_eq!(item.body, body);
    assert_eq!(item.todo.unwrap().state, TodoState::Done);
    assert!(matches!(
        rejected(&s, || edit_stages(
            &s,
            &id,
            StagesEdit::Remove {
                stage: stage.clone()
            },
            Expect::Any,
            ACTOR
        )),
        OpError::LastStage
    ));
    edit_stages(
        &s,
        &id,
        StagesEdit::Add {
            name: "another".into(),
            after: Some(stage.clone()),
        },
        Expect::Any,
        ACTOR,
    )
    .unwrap();
    for edit in [
        StagesEdit::Rename {
            stage: stage.clone(),
            name: "renamed".into(),
        },
        StagesEdit::Move {
            stage: stage.clone(),
            to: 100,
        },
        StagesEdit::SetNote {
            stage: stage.clone(),
            note: Some("text".into()),
        },
        StagesEdit::Remove { stage },
    ] {
        edit_stages(&s, &id, edit, Expect::Any, ACTOR).unwrap();
    }
}

#[test]
fn resources_and_workflows() {
    let (_dir, s, i) = fixture();
    let id = &i.roots()[0];
    let (rid, _) = add_resource(
        &s,
        id,
        NewResource {
            url: "https://example.org/".into(),
            ..Default::default()
        },
        Expect::Any,
        ACTOR,
    )
    .unwrap();
    let hash = s.put_blob(b"archive").unwrap();
    set_archive(&s, id, &rid, &hash, Some("title"), Expect::Any, ACTOR).unwrap();
    let item = load_item(&s, id).unwrap().0;
    let r = item.resource(&rid).unwrap();
    assert_eq!(r.archive, Some(hash));
    assert_eq!(r.title.as_deref(), Some("title"));
    remove_resource(&s, id, &rid, Expect::Any, ACTOR).unwrap();
    assert!(s.has_blob(&hash));
    assert!(load_workflow(&s, "new").unwrap().is_none());
    let mut w = Workflow::simple();
    let old = save_workflow(&s, "new", &w, Expect::Absent, ACTOR)
        .unwrap()
        .hash
        .unwrap();
    w.name = "renamed".into();
    save_workflow(&s, "new", &w, Expect::Hash(old), ACTOR).unwrap();
    assert!(
        rejected(&s, || save_workflow(
            &s,
            "new",
            &w,
            Expect::Hash(old),
            ACTOR
        ))
        .is_stale()
    );
    assert_eq!(load_workflow(&s, "new").unwrap().unwrap().0, w);
    assert_eq!(list_workflows(&s).unwrap().len(), 3);
}

#[test]
fn stale_item_operations_preserve_all_docs_and_journal() {
    let (_dir, s, i) = fixture();
    let id = &i.roots()[2];
    let old = Expect::Hash(i.get(id).unwrap().hash);
    update_item(
        &s,
        id,
        ItemPatch {
            title: Some("changed".into()),
            ..Default::default()
        },
        old,
        ACTOR,
    )
    .unwrap();
    macro_rules! stale {
        ($op:expr) => {
            assert!(rejected(&s, || $op).is_stale())
        };
    }
    stale!(update_item(&s, id, ItemPatch::default(), old, ACTOR));
    stale!(set_cancelled(&s, id, false, old, ACTOR));
    stale!(set_stage(&s, id, "absent", StageStatus::Done, old, ACTOR));
    stale!(edit_stages(
        &s,
        id,
        StagesEdit::Remove {
            stage: "absent".into()
        },
        old,
        ACTOR
    ));
    stale!(add_resource(&s, id, NewResource::default(), old, ACTOR));
    stale!(remove_resource(&s, id, "absent", old, ACTOR));
    stale!(set_archive(
        &s,
        id,
        "absent",
        &Hash::of(b"x"),
        None,
        old,
        ACTOR
    ));
    stale!(move_item(&s, &i, id, Placement::Last(None), old, ACTOR));
    stale!(delete_item(&s, &i, id, DeleteMode::Subtree, ACTOR));
}

#[test]
fn full_log_prevents_item_save() {
    let (_dir, s, i) = fixture();
    let id = &i.roots()[2];
    s.write(
        &DocPath::events(id),
        &vec![b'x'; MAX_DOC_BYTES as usize],
        Expect::Any,
        ACTOR,
    )
    .unwrap();
    rejected(&s, || set_cancelled(&s, id, true, Expect::Any, ACTOR));
}

#[test]
fn normalizing_metadata_preserves_nested_extensions_and_text() {
    let (_dir, s, i) = fixture();
    let id = i.roots()[2];
    let path = DocPath::item(&id);
    let (mut item, h) = load_item(&s, &id).unwrap();
    item.body = "\r\n+++\n\0last".into();
    let t = item.todo.as_mut().unwrap();
    t.stages[0].extra.insert("external".into(), 42.into());
    t.extra.insert("description".into(), "external data".into());
    item.extra.insert("user-field".into(), true.into());
    s.write(&path, &item.to_bytes(), Expect::Hash(h), ACTOR)
        .unwrap();
    let stale_state = String::from_utf8(item.to_bytes())
        .unwrap()
        .replace("state = \"open\"", "state = \"done\"");
    fs::write(s.dir().join(path.as_str()), stale_state).unwrap();
    update_item(
        &s,
        &id,
        ItemPatch {
            tags: Some(vec!["z".into(), "a".into(), "a".into()]),
            ..Default::default()
        },
        Expect::Any,
        ACTOR,
    )
    .unwrap();
    let normalized = load_item(&s, &id).unwrap().0;
    assert_eq!(normalized.extra, item.extra);
    assert_eq!(normalized.todo, item.todo);
    assert_eq!(normalized.body, item.body);
    assert_eq!(normalized.tags, ["a", "z"]);
    let history = events::parse(&log(&s, &id));
    assert!(
        matches!(&history.last().unwrap().kind, EventKind::Labels { added, removed } if added == &["a", "z"] && removed == &["reading", "slurm"])
    );
    assert!(matches!(
        history[history.len() - 2].kind,
        EventKind::State {
            from: TodoState::Done,
            to: TodoState::Open
        }
    ));
}

#[test]
fn invalid_user_fields_never_touch_docs_or_journal() {
    let (_dir, s, i) = fixture();
    let note = &i.roots()[0];
    assert!(matches!(
        rejected(&s, || update_item(
            &s,
            note,
            ItemPatch {
                due: Some(None),
                ..Default::default()
            },
            Expect::Any,
            ACTOR
        )),
        OpError::NotATodo(_)
    ));
    assert!(matches!(
        rejected(&s, || add_resource(
            &s,
            note,
            NewResource {
                url: "relative/path".into(),
                ..Default::default()
            },
            Expect::Any,
            ACTOR
        )),
        OpError::Invalid(_)
    ));
    assert!(matches!(
        rejected(&s, || create_item(
            &s,
            &i,
            NewItem {
                title: "two\nlines".into(),
                ..Default::default()
            },
            ACTOR
        )),
        OpError::Invalid(_)
    ));
    let mut workflow = Workflow::simple();
    workflow.stages.clear();
    assert!(matches!(
        rejected(&s, || save_workflow(
            &s,
            "new",
            &workflow,
            Expect::Absent,
            ACTOR
        )),
        OpError::Invalid(_)
    ));
    fs::write(s.dir().join("workflows/broken.toml"), b"invalid").unwrap();
    assert_eq!(list_workflows(&s).unwrap().len(), 2);
}

#[test]
fn concurrent_any_updates_preserve_both_accepted_fields() {
    let (_dir, s, i) = fixture();
    let id = i.roots()[0];
    let start = std::sync::Barrier::new(2);
    let run = |patch| {
        start.wait();
        update_item(&s, &id, patch, Expect::Any, ACTOR)
    };
    std::thread::scope(|threads| {
        let title = threads.spawn(|| {
            run(ItemPatch {
                title: Some("updated title".into()),
                ..Default::default()
            })
        });
        let body = run(ItemPatch {
            body: Some("updated body".into()),
            ..Default::default()
        });
        let title = title.join().unwrap();
        let item = load_item(&s, &id).unwrap().0;
        match title {
            Ok(_) => assert_eq!(item.title, "updated title"),
            Err(e) => assert!(e.is_stale()),
        }
        match body {
            Ok(_) => assert_eq!(item.body, "updated body"),
            Err(e) => assert!(e.is_stale()),
        }
    });
}

#[test]
fn moves_refuse_actual_cycles_and_impossible_ties() {
    let (_dir, s, i) = fixture();
    let a = i.roots()[0];
    let b = i.roots()[1];
    let peer = i.children(&b)[1];
    assert!(matches!(
        rejected(&s, || move_item(
            &s,
            &i,
            &a,
            Placement::Before(peer),
            Expect::Any,
            ACTOR
        )),
        OpError::Invalid(_)
    ));
    move_item(&s, &i, &b, Placement::Last(Some(a)), Expect::Any, ACTOR).unwrap();
    assert!(matches!(
        rejected(&s, || move_item(
            &s,
            &i,
            &a,
            Placement::Last(Some(b)),
            Expect::Any,
            ACTOR
        )),
        OpError::Cycle { .. }
    ));
}

#[test]
fn adjacent_external_keys_use_id_order_or_refuse() {
    let (_dir, s, i) = fixture();
    let left = i.roots()[0];
    let right = i.roots()[1];
    let moving = i.roots()[2];
    for (id, key) in [(left, "A"), (right, "A0")] {
        let (mut item, hash) = load_item(&s, &id).unwrap();
        item.position = key.parse().unwrap();
        s.write(
            &DocPath::item(&id),
            &item.to_bytes(),
            Expect::Hash(hash),
            ACTOR,
        )
        .unwrap();
    }
    let i = Index::build(&s).unwrap();
    let history = log(&s, &moving);
    move_item(
        &s,
        &i,
        &moving,
        Placement::Before(right),
        Expect::Any,
        ACTOR,
    )
    .unwrap();
    assert_eq!(Index::build(&s).unwrap().roots(), &[left, moving, right]);
    assert_eq!(history, log(&s, &moving));
}

#[test]
fn delete_modes_check_descendants_and_preserve_other_histories() {
    for mode in [DeleteMode::Subtree, DeleteMode::Reparent] {
        let (_dir, s, i) = fixture();
        let root = i.roots()[1];
        let kids = i.children(&root);
        let child = kids[0];
        update_item(
            &s,
            &child,
            ItemPatch {
                title: Some("edited".into()),
                ..Default::default()
            },
            Expect::Any,
            ACTOR,
        )
        .unwrap();
        assert!(rejected(&s, || delete_item(&s, &i, &root, mode, ACTOR)).is_stale());
        s.write(&DocPath::events(&child), b"old history", Expect::Any, ACTOR)
            .unwrap();
        let live = Index::build(&s).unwrap();
        let before = s.list().unwrap();
        let changes = delete_item(&s, &live, &root, mode, ACTOR).unwrap();
        assert_eq!(changes.len(), kids.len() + 1);
        for (path, hash) in before {
            if path
                .item_id()
                .is_none_or(|id| id != root && !kids.contains(&id))
            {
                assert_eq!(s.read(&path).unwrap().unwrap().1, hash);
            }
        }
        assert!(s.read(&DocPath::events(&root)).unwrap().is_none());
        assert!(s.read(&DocPath::item(&root)).unwrap().is_none());
        for kid in kids {
            if mode == DeleteMode::Reparent {
                assert_eq!(load_item(&s, kid).unwrap().0.parent, None);
                assert!(matches!(
                    events::parse(&log(&s, kid)).last().unwrap().kind,
                    EventKind::Moved { parent: None }
                ));
            } else {
                assert!(s.read(&DocPath::item(kid)).unwrap().is_none());
                assert!(s.read(&DocPath::events(kid)).unwrap().is_none());
            }
        }
        if mode == DeleteMode::Reparent {
            assert!(log(&s, &child).starts_with(b"old history\n"));
            assert_eq!(&Index::build(&s).unwrap().roots()[1..3], kids);
        }
    }
}

fn random_op(s: &Store, op: u8, n: usize) {
    let index = Index::build(s).unwrap();
    let entries = index.entries();
    if op == 8 || entries.is_empty() {
        create_item(
            s,
            &index,
            NewItem {
                kind: Kind::Todo,
                title: n.to_string(),
                ..Default::default()
            },
            ACTOR,
        )
        .unwrap();
        return;
    }
    let id = entries[n % entries.len()].id;
    if op == 9 {
        move_item(s, &index, &id, Placement::Last(None), Expect::Any, ACTOR).unwrap();
        return;
    }
    if op == 10 {
        let mode = if n.is_multiple_of(2) {
            DeleteMode::Reparent
        } else {
            DeleteMode::Subtree
        };
        match delete_item(s, &index, &id, mode, ACTOR) {
            Ok(_) => (),
            Err(OpError::Invalid(p)) if p.iter().all(|p| p.key == "position") => (),
            Err(e) => panic!("unexpected deletion error: {e}"),
        }
        return;
    }
    let item = load_item(s, &id).unwrap().0;
    let stage = item
        .todo
        .as_ref()
        .map(|t| t.stages[n % t.stages.len()].id.clone());
    match (op, stage) {
        (0, Some(stage)) => {
            set_stage(s, &id, &stage, StageStatus::ALL[n % 5], Expect::Any, ACTOR).unwrap();
        }
        (1, Some(_)) => {
            set_cancelled(s, &id, n.is_multiple_of(2), Expect::Any, ACTOR).unwrap();
        }
        (2, Some(stage)) => {
            edit_stages(
                s,
                &id,
                StagesEdit::Add {
                    name: n.to_string(),
                    after: Some(stage),
                },
                Expect::Any,
                ACTOR,
            )
            .unwrap();
        }
        (3, Some(stage)) if item.todo.unwrap().stages.len() > 1 => {
            edit_stages(s, &id, StagesEdit::Remove { stage }, Expect::Any, ACTOR).unwrap();
        }
        (4, Some(stage)) => {
            edit_stages(
                s,
                &id,
                StagesEdit::Move { stage, to: n },
                Expect::Any,
                ACTOR,
            )
            .unwrap();
        }
        (5, _) => {
            add_resource(
                s,
                &id,
                NewResource {
                    url: format!("https://example.org/{n}"),
                    ..Default::default()
                },
                Expect::Any,
                ACTOR,
            )
            .unwrap();
        }
        (6, _) if !item.resources.is_empty() => {
            remove_resource(
                s,
                &id,
                &item.resources[n % item.resources.len()].id,
                Expect::Any,
                ACTOR,
            )
            .unwrap();
        }
        _ => {
            update_item(
                s,
                &id,
                ItemPatch {
                    title: Some(n.to_string()),
                    ..Default::default()
                },
                Expect::Any,
                ACTOR,
            )
            .unwrap();
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4))]
    #[test]
    fn generated_sequences(steps in prop::collection::vec((0u8..11,any::<usize>()),200)) {
        let (_dir,s,_) = fixture();
        for (op,n) in steps {
            random_op(&s,op,n);
        }
        let index = Index::build(&s).unwrap();
        prop_assert!(index.unreadable().is_empty());
        prop_assert!(index.lost().is_empty());
        for e in index.entries() {
            prop_assert!(load_item(&s,&e.id).unwrap().0.validate().is_empty());
        }
    }
}
