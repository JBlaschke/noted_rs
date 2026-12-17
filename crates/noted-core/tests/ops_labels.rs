//! Label operations through the same hash-checked entry points used by front ends.

use std::{collections::BTreeSet, fs, path::Path};

use noted_core::{
    Change, DocPath, Expect, Hash, Index, Item, ItemId, LabelDef, Store, StoreError,
    config::StoreConfig,
    events::{self, EventKind},
    limits::{MAX_BOARD_COLUMNS, MAX_DOC_BYTES, MAX_LABEL_DESCRIPTION_CHARS, MAX_LABELS},
    merge3,
    ops::{self, OpError},
};

const ACTOR: &str = "label-test";

fn copy(src: &Path, dest: &Path) {
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let out = dest.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir(&out).unwrap();
            copy(&entry.path(), &out);
        } else {
            fs::copy(entry.path(), out).unwrap();
        }
    }
}

fn fixture(name: &str) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
        dir.path(),
    );
    let store = Store::open(dir.path()).unwrap();
    (dir, store)
}

fn bytes(store: &Store, path: &DocPath) -> Vec<u8> {
    store.read(path).unwrap().unwrap().0
}

fn marker(store: &Store) -> Hash {
    ops::load_config(store).unwrap().1
}

fn refused<T>(store: &Store, run: impl FnOnce() -> Result<T, OpError>) -> OpError {
    let before = store.preview_snapshot().unwrap();
    let e = run().err().expect("operation must be refused");
    assert_eq!(store.preview_snapshot().unwrap(), before);
    e
}

fn exact_changes(store: &Store, head: u64, expected: &BTreeSet<DocPath>) {
    let page = store.changes_since(head, expected.len() + 1).unwrap();
    assert!(!page.more);
    assert_eq!(store.plan_head().unwrap() - head, expected.len() as u64);
    let paths: BTreeSet<_> = page
        .changes
        .into_iter()
        .map(|c| {
            assert_eq!(c.actor, ACTOR);
            c.path
        })
        .collect();
    assert_eq!(&paths, expected);
}

fn define(store: &Store, name: &str, def: LabelDef) -> Result<Change, OpError> {
    ops::define_label(store, name, def, Expect::Hash(marker(store)), ACTOR)
}

#[test]
fn first_definition_and_raise_are_one_marker_write() {
    let (_dir, store) = fixture("store-basic");
    let path = DocPath::config();
    let base = String::from_utf8(bytes(&store, &path)).unwrap();
    assert!(base.starts_with("schema = 1\n"));
    let mut expected = store.preview_snapshot().unwrap();
    let change = define(&store, "lab", LabelDef::default()).unwrap();
    let wanted = base.replacen("schema = 1", "schema = 2", 1) + "\n[labels.lab]\n";
    assert_eq!(bytes(&store, &path), wanted.as_bytes());
    exact_changes(&store, expected.head, &[path.clone()].into());
    expected.head += 1;
    assert_eq!(change.seq, expected.head);
    assert_eq!(change.path, path);
    expected.docs.insert(path, Hash::of(wanted.as_bytes()));
    assert_eq!(store.preview_snapshot().unwrap(), expected);
}

#[test]
fn define_replaces_optional_fields_and_checks_bounds() {
    let (_dir, store) = fixture("store-basic");
    let text = "é".repeat(MAX_LABEL_DESCRIPTION_CHARS);
    let mut def = LabelDef {
        color: Some("#A1B2C3".parse().unwrap()),
        description: Some(text.clone()),
    };
    for (color, description) in [(true, true), (false, true), (false, false)] {
        if !color {
            def.color = None;
        }
        if !description {
            def.description = None;
        }
        define(&store, "lab", def.clone()).unwrap();
        assert_eq!(store.config().unwrap().labels["lab"], def);
        let mut suffix = "\n[labels.lab]\n".to_string();
        if color {
            suffix.push_str("color = \"#a1b2c3\"\n");
        }
        if description {
            suffix.push_str(&format!("description = \"{text}\"\n"));
        }
        assert!(bytes(&store, &DocPath::config()).ends_with(suffix.as_bytes()));
    }
    for bad in [
        format!("{text}x"),
        "new\nline".into(),
        "carriage\rreturn".into(),
    ] {
        let bad_def = LabelDef {
            description: Some(bad),
            ..Default::default()
        };
        assert!(matches!(
            refused(&store, || define(&store, "lab", bad_def)),
            OpError::Invalid(_)
        ));
    }
    assert!(matches!(
        refused(&store, || define(&store, "Bad", def.clone())),
        OpError::Invalid(_)
    ));
    let (mut config, hash) = ops::load_config(&store).unwrap();
    for n in 1..MAX_LABELS {
        config.labels.insert(format!("l{n}"), def.clone());
    }
    store
        .write(
            &DocPath::config(),
            &config.to_bytes(),
            Expect::Hash(hash),
            "setup",
        )
        .unwrap();
    define(&store, "lab", def.clone()).unwrap();
    assert!(matches!(
        refused(&store, || define(&store, "overflow", def.clone())),
        OpError::Invalid(_)
    ));
    config.board.columns = (0..=MAX_BOARD_COLUMNS).map(|n| format!("c{n}")).collect();
    store
        .write(&DocPath::config(), &config.to_bytes(), Expect::Any, "setup")
        .unwrap();
    def.description = Some("updated".into());
    assert!(matches!(
        refused(&store, || define(&store, "lab", def)),
        OpError::Invalid(problems) if problems.len() == 1 && problems[0].key == "board.columns"
    ));
}

#[test]
fn set_labels_validates_then_removes_and_adds_with_one_true_delta() {
    let (_dir, store) = fixture("store-basic");
    let (id, _) = ops::create_item(
        &store,
        &Index::build(&store).unwrap(),
        ops::NewItem {
            title: "Note".into(),
            tags: vec!["gone".into(), "keep".into(), "also-gone".into()],
            ..Default::default()
        },
        ACTOR,
    )
    .unwrap();
    let log = DocPath::events(&id);
    let old_log = bytes(&store, &log);
    let created = events::parse(&old_log);
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].kind, EventKind::Created);
    let edit = |add: &[&str], remove: &[&str], hash| {
        ops::set_labels(
            &store,
            &id,
            &add.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &remove.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            Expect::Hash(hash),
            ACTOR,
        )
    };
    let hash = ops::load_item(&store, &id).unwrap().1;
    for (add, remove) in [(&["Bad"][..], &[][..]), (&[][..], &["!"][..])] {
        assert!(matches!(
            refused(&store, || edit(add, remove, hash)),
            OpError::Invalid(_)
        ));
    }
    let head = store.plan_head().unwrap();
    edit(
        &["z", "keep", "a", "z"],
        &["keep", "missing", "gone", "also-gone"],
        hash,
    )
    .unwrap();
    exact_changes(&store, head, &[DocPath::item(&id), log.clone()].into());
    let (item, current) = ops::load_item(&store, &id).unwrap();
    assert_eq!(item.tags, ["a", "keep", "z"]);
    assert!(
        String::from_utf8(item.to_bytes())
            .unwrap()
            .contains("tags = [\"a\", \"keep\", \"z\"]")
    );
    let history = bytes(&store, &log);
    let delta = events::parse(history.strip_prefix(old_log.as_slice()).unwrap());
    assert_eq!(delta.len(), 1);
    assert_eq!(
        delta[0].kind,
        EventKind::Labels {
            added: vec!["a".into(), "z".into()],
            removed: vec!["also-gone".into(), "gone".into()]
        }
    );
    assert!(refused(&store, || edit(&[], &["z"], hash)).is_stale());
    edit(&["z", "keep", "a"], &["a", "keep", "z"], current).unwrap();
    assert_eq!(bytes(&store, &log), history);
    assert_eq!(store.config().unwrap().schema, 1);
}

#[test]
fn bulk_changes_the_definition_column_and_every_carrier_including_a_lost_note() {
    let (_dir, store) = fixture("store-v12");
    let ids = [
        "01M8RQKSEG0000000000000002",
        "01M8RQKTDR0000000000000003",
        "01M8RQM0980000000000000009",
    ]
    .map(|s| s.parse::<ItemId>().unwrap());
    let (mut lost, hash) = ops::load_item(&store, &ids[2]).unwrap();
    lost.parent = Some(ItemId::generate());
    store
        .write(
            &DocPath::item(&lost.id),
            &lost.to_bytes(),
            Expect::Hash(hash),
            "setup",
        )
        .unwrap();
    let log = DocPath::events(&lost.id);
    let mut history = store.read(&log).unwrap().map_or(Vec::new(), |d| d.0);
    history.extend_from_slice(br#"{"type":"future","extra":12}"#);
    store.write(&log, &history, Expect::Any, "setup").unwrap();

    let (mut expected_config, hash) = ops::load_config(&store).unwrap();
    expected_config.board.columns.insert(1, "hpc".into());
    store
        .write(
            &DocPath::config(),
            &expected_config.to_bytes(),
            Expect::Hash(hash),
            "setup",
        )
        .unwrap();
    let mut paths = BTreeSet::from([DocPath::config()]);
    for id in &ids {
        paths.extend([DocPath::item(id), DocPath::events(id)]);
    }
    for (from, to) in [("hpc", Some("work")), ("work", None)] {
        let head = store.plan_head().unwrap();
        let old = ids.map(|id| {
            (
                ops::load_item(&store, &id).unwrap().0,
                store
                    .read(&DocPath::events(&id))
                    .unwrap()
                    .map_or(Vec::new(), |d| d.0),
            )
        });
        let hash = marker(&store);
        let def = expected_config.labels.remove(from).unwrap();
        let changes = if let Some(to) = to {
            expected_config.labels.insert(to.into(), def);
            expected_config.board.columns[1] = to.into();
            ops::rename_label(&store, from, to, &hash, ACTOR)
        } else {
            expected_config.board.columns.remove(1);
            ops::delete_label(&store, from, &hash, ACTOR)
        }
        .unwrap();
        assert_eq!(
            changes.into_iter().map(|c| c.path).collect::<BTreeSet<_>>(),
            paths
        );
        exact_changes(&store, head, &paths);
        assert_eq!(
            bytes(&store, &DocPath::config()),
            expected_config.to_bytes()
        );
        for (mut item, mut prefix) in old {
            let (after, _) = ops::load_item(&store, &item.id).unwrap();
            item.tags.retain(|t| t != from);
            item.tags.extend(to.map(str::to_owned));
            item.tags.sort();
            item.updated = after.updated;
            assert_eq!(item, after);
            if !prefix.is_empty() && !prefix.ends_with(b"\n") {
                prefix.push(b'\n');
            }
            let history = bytes(&store, &DocPath::events(&item.id));
            let suffix = history.strip_prefix(prefix.as_slice()).unwrap();
            assert_eq!(suffix.iter().filter(|b| **b == b'\n').count(), 1);
            let delta = events::parse(suffix);
            assert_eq!(delta.len(), 1);
            assert_eq!(suffix, delta[0].to_line().as_bytes());
            assert_eq!(delta[0].at, after.updated);
            assert_eq!(delta[0].actor, ACTOR);
            assert_eq!(
                delta[0].kind,
                EventKind::Labels {
                    added: to.map(str::to_owned).into_iter().collect(),
                    removed: vec![from.into()]
                }
            );
        }
    }
}

#[test]
fn bulk_normalization_reports_the_state_before_the_label_delta() {
    let (_dir, store) = fixture("store-v12");
    let id = "01M8RQKSEG0000000000000002".parse().unwrap();
    let path = DocPath::item(&id);
    let log = DocPath::events(&id);
    let (mut item, _) = ops::load_item(&store, &id).unwrap();
    item.todo.as_mut().unwrap().state = noted_core::TodoState::Done;
    fs::write(store.dir().join(path.as_str()), item.to_bytes()).unwrap();
    store.reconcile().unwrap();
    let prefix = bytes(&store, &log);
    ops::rename_label(&store, "doing", "active", &marker(&store), ACTOR).unwrap();
    let history = bytes(&store, &log);
    let appended = events::parse(history.strip_prefix(prefix.as_slice()).unwrap());
    assert_eq!(
        appended.into_iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            EventKind::State {
                from: noted_core::TodoState::Done,
                to: noted_core::TodoState::Open
            },
            EventKind::Labels {
                added: vec!["active".into()],
                removed: vec!["doing".into()]
            }
        ]
    );
}

#[test]
fn label_lifetime_is_definition_carrier_or_column() {
    let (_dir, store) = fixture("store-v12");
    let (mut config, hash) = ops::load_config(&store).unwrap();
    config.board.columns.insert(2, "column-only".into());
    config.labels.insert("defined".into(), LabelDef::default());
    store
        .write(
            &DocPath::config(),
            &config.to_bytes(),
            Expect::Hash(hash),
            "setup",
        )
        .unwrap();
    let hash = marker(&store);
    let rename = |from, to| ops::rename_label(&store, from, to, &hash, ACTOR);
    for to in ["column-only", "defined", "reading"] {
        assert!(
            matches!(refused(&store, || rename("hpc", to)), OpError::LabelExists(name) if name == to)
        );
    }
    for to in ["hpc", "Not valid"] {
        assert!(matches!(
            refused(&store, || rename("hpc", to)),
            OpError::Invalid(_)
        ));
    }
    assert!(
        matches!(refused(&store, || rename("missing", "new")), OpError::UnknownLabel(s) if s=="missing")
    );
    assert!(
        matches!(refused(&store, || ops::delete_label(&store,"missing", &hash, ACTOR)), OpError::UnknownLabel(s) if s=="missing")
    );
    let head = store.plan_head().unwrap();
    rename("column-only", "empty").unwrap();
    exact_changes(&store, head, &[DocPath::config()].into());
    config.board.columns[2] = "empty".into();
    assert_eq!(store.config().unwrap(), config);
    let head = store.plan_head().unwrap();
    ops::delete_label(&store, "empty", &marker(&store), ACTOR).unwrap();
    exact_changes(&store, head, &[DocPath::config()].into());
    config.board.columns.remove(2);
    assert_eq!(store.config().unwrap(), config);

    let hash = marker(&store);
    let id = "01M8RQM0980000000000000009".parse().unwrap();
    let paths = [DocPath::item(&id), DocPath::events(&id)].into();
    let head = store.plan_head().unwrap();
    ops::rename_label(&store, "reading", "novel", &hash, ACTOR).unwrap();
    exact_changes(&store, head, &paths);
    assert_eq!(
        ops::load_item(&store, &id).unwrap().0.tags,
        ["hpc", "novel"]
    );
    let head = store.plan_head().unwrap();
    ops::delete_label(&store, "novel", &hash, ACTOR).unwrap();
    exact_changes(&store, head, &paths);
    assert_eq!(ops::load_item(&store, &id).unwrap().0.tags, ["hpc"]);
}

#[test]
fn bulk_marker_rewrites_check_both_result_counts_and_allow_repair() {
    let (_dir, store) = fixture("store-v12");
    for (definitions, columns, key) in [
        (MAX_LABELS + 2, MAX_BOARD_COLUMNS + 2, "labels"),
        (MAX_LABELS, MAX_BOARD_COLUMNS + 2, "board.columns"),
    ] {
        let config = install_with_counts(&store, definitions, columns);
        let hash = Hash::of(&config.to_bytes());
        let rename = refused(&store, || {
            ops::rename_label(&store, "l0", "new", &hash, ACTOR)
        });
        let delete = refused(&store, || ops::delete_label(&store, "c1", &hash, ACTOR));
        for error in [rename, delete] {
            assert!(matches!(error, OpError::Invalid(p) if p.len() == 1 && p[0].key == key));
        }
    }

    // Removing one name from both lists brings both counts exactly to the writable limit.
    let mut expected = install_with_counts(&store, MAX_LABELS + 1, MAX_BOARD_COLUMNS + 1);
    let hash = marker(&store);
    let head = store.plan_head().unwrap();
    ops::delete_label(&store, "l0", &hash, ACTOR).unwrap();
    expected.labels.remove("l0");
    expected.board.columns.remove(0);
    exact_changes(&store, head, &[DocPath::config()].into());
    assert_eq!(bytes(&store, &DocPath::config()), expected.to_bytes());
}

fn install_with_counts(store: &Store, definitions: usize, columns: usize) -> StoreConfig {
    let (mut config, hash) = ops::load_config(store).unwrap();
    config.labels = (0..definitions)
        .map(|n| (format!("l{n}"), LabelDef::default()))
        .collect();
    config.board.columns = (0..columns).map(|n| format!("c{n}")).collect();
    config.board.columns[0] = "l0".into();
    store
        .write(
            &DocPath::config(),
            &config.to_bytes(),
            Expect::Hash(hash),
            "setup",
        )
        .unwrap();
    config
}

#[test]
fn oversized_counts_allow_a_marker_check_but_not_its_promotion_to_write() {
    let (_dir, store) = fixture("store-v12");
    let mut config = install_with_counts(&store, MAX_LABELS + 2, MAX_BOARD_COLUMNS + 2);
    let hash = marker(&store);
    let id = "01M8RQM0980000000000000009".parse().unwrap();
    let paths = [DocPath::item(&id), DocPath::events(&id)].into();
    let head = store.plan_head().unwrap();
    ops::rename_label(&store, "reading", "novel", &hash, ACTOR).unwrap();
    exact_changes(&store, head, &paths);
    let head = store.plan_head().unwrap();
    ops::delete_label(&store, "novel", &hash, ACTOR).unwrap();
    exact_changes(&store, head, &paths);
    assert_eq!(marker(&store), hash);

    // A hand-edited schema 1 marker over the fixture's schema 2 `hpc` todos.
    // The same carrier-only plan would now rewrite the marker to raise its schema.
    config.schema = 1;
    fs::write(
        store.dir().join(DocPath::config().as_str()),
        config.to_bytes(),
    )
    .unwrap();
    store.reconcile().unwrap();
    let error = refused(&store, || {
        ops::delete_label(&store, "hpc", &marker(&store), ACTOR)
    });
    assert!(matches!(error, OpError::Invalid(p) if p.len() == 1 && p[0].key == "labels"));
}

#[test]
fn define_label_allows_identical_bytes_but_refuses_a_rewrite_over_the_column_limit() {
    let (_dir, store) = fixture("store-v12");
    let path = DocPath::config();
    let mut config = store.config().unwrap();
    config.labels = (0..MAX_LABELS)
        .map(|i| (format!("label{i}"), LabelDef::default()))
        .collect();
    config.board.columns = (0..=MAX_BOARD_COLUMNS)
        .map(|i| format!("label{i}"))
        .collect();
    let raw = config.to_bytes();
    let head = store.plan_head().unwrap();
    fs::write(store.dir().join(path.as_str()), &raw).unwrap();
    store.reconcile().unwrap();
    let (shown, hash) = ops::load_config(&store).unwrap();
    assert_eq!(shown.schema, 2);
    assert_eq!(shown.to_bytes(), raw);
    let previous = store.changes_since(head, 1).unwrap().changes.pop().unwrap();
    assert_eq!(previous.path, path);
    assert_eq!(previous.hash, Some(hash));
    let snapshot = store.preview_snapshot().unwrap();
    let journal_path = store.state_dir().join("changes.jsonl");
    let journal = fs::read(&journal_path).unwrap();
    let unchanged = || {
        assert_eq!(bytes(&store, &path), raw);
        assert_eq!(fs::read(&journal_path).unwrap(), journal);
        assert_eq!(store.preview_snapshot().unwrap(), snapshot);
    };
    let mut def = shown.labels["label1"].clone();
    let submit = |def| ops::define_label(&store, "label1", def, Expect::Hash(hash), ACTOR);
    assert_eq!(submit(def.clone()).unwrap(), previous);
    unchanged();
    def.description = Some("revised".into());
    assert!(
        matches!(submit(def), Err(OpError::Invalid(p)) if p.len() == 1 && p[0].key == "board.columns")
    );
    unchanged();
}

#[test]
fn set_labels_refuses_to_raise_a_marker_with_too_many_definitions() {
    check_set_labels_raise_refusal(MAX_LABELS + 1, MAX_BOARD_COLUMNS, "labels");
}

#[test]
fn set_labels_refuses_to_raise_a_marker_with_too_many_columns() {
    check_set_labels_raise_refusal(MAX_LABELS, MAX_BOARD_COLUMNS + 1, "board.columns");
}

fn hand_edit_counts(store: &Store, schema: u32, definitions: usize, columns: usize) {
    let mut config = store.config().unwrap();
    config.schema = schema;
    for i in config.labels.len()..definitions {
        config
            .labels
            .insert(format!("extra{i}"), LabelDef::default());
    }
    for i in config.board.columns.len()..columns {
        config.board.columns.push(format!("c{i}"));
    }
    fs::write(
        store.dir().join(DocPath::config().as_str()),
        config.to_bytes(),
    )
    .unwrap();
    store.reconcile().unwrap();
}

fn check_set_labels_raise_refusal(definitions: usize, columns: usize, key: &str) {
    let (_dir, store) = fixture("store-v12");
    hand_edit_counts(&store, 1, definitions, columns);
    let t1 = "01M8RQKSEG0000000000000002".parse().unwrap();
    let paths = [DocPath::item(&t1), DocPath::events(&t1), DocPath::config()];
    let before = paths.each_ref().map(|p| bytes(&store, p));
    let journal = store.state_dir().join("changes.jsonl");
    let journal_before = fs::read(&journal).unwrap();
    let snapshot = store.preview_snapshot().unwrap();
    let result = ops::set_labels(
        &store,
        &t1,
        &["undefined".into()],
        &[],
        Expect::Hash(Hash::of(&before[0])),
        ACTOR,
    );
    assert!(
        matches!(&result, Err(OpError::Invalid(problems)) if problems.len() == 1 && problems[0].key == key),
        "{result:?}"
    );
    assert_eq!(paths.each_ref().map(|p| bytes(&store, p)), before);
    assert_eq!(fs::read(&journal).unwrap(), journal_before);
    assert_eq!(store.preview_snapshot().unwrap(), snapshot);
}

#[test]
fn set_labels_accepts_excess_counts_when_no_marker_write_is_needed() {
    // The note needs only schema 1; the todo needs schema 2 and already has it.
    for (schema, id) in [
        (1, "01M8RQKRF80000000000000001"),
        (2, "01M8RQKSEG0000000000000002"),
    ] {
        let (_dir, store) = fixture("store-v12");
        hand_edit_counts(&store, schema, MAX_LABELS + 1, MAX_BOARD_COLUMNS + 1);
        let before = bytes(&store, &DocPath::config());
        let head = store.plan_head().unwrap();
        let id = id.parse().unwrap();
        let (mut expected, hash) = ops::load_item(&store, &id).unwrap();
        ops::set_labels(
            &store,
            &id,
            &["undefined".into()],
            &[],
            Expect::Hash(hash),
            ACTOR,
        )
        .unwrap();
        exact_changes(
            &store,
            head,
            &[DocPath::item(&id), DocPath::events(&id)].into(),
        );
        assert_eq!(bytes(&store, &DocPath::config()), before);
        expected.tags.push("undefined".into());
        assert_eq!(ops::load_item(&store, &id).unwrap().0.tags, expected.tags);
    }
}

#[test]
fn stale_marker_takes_precedence_over_an_unscannable_item() {
    let (_dir, store) = fixture("store-basic");
    let old = marker(&store);
    define(&store, "lab", LabelDef::default()).unwrap();
    let current = marker(&store);
    let large = store
        .dir()
        .join(DocPath::item(&ItemId::generate()).as_str());
    fs::File::create(&large)
        .unwrap()
        .set_len(MAX_DOC_BYTES + 1)
        .unwrap();
    let before = store.list().unwrap();
    let head = store.plan_head().unwrap();
    for res in [
        ops::rename_label(&store, "lab", "work", &old, ACTOR),
        ops::delete_label(&store, "lab", &old, ACTOR),
    ] {
        assert!(
            matches!(res, Err(OpError::Store(StoreError::Stale { path, current: Some(h) })) if path==DocPath::config() && h==current)
        );
    }
    assert_eq!(store.plan_head().unwrap(), head);
    assert_eq!(store.list().unwrap(), before);
}

#[test]
fn oversized_marker_checks_the_shown_version_before_reporting_its_size() {
    let (_dir, store) = fixture("store-v12");
    let path = DocPath::config();
    let mut raw = bytes(&store, &path);
    let shown = Hash::of(&raw);
    raw.resize(MAX_DOC_BYTES as usize + 1, b' ');
    let current = Hash::of(&raw);
    let mut expected = store.preview_snapshot().unwrap();
    fs::write(store.dir().join(path.as_str()), raw).unwrap();
    expected.docs.insert(path.clone(), current);

    for version in [shown, current] {
        let errors = [
            ops::rename_label(&store, "hpc", "work", &version, ACTOR).unwrap_err(),
            ops::delete_label(&store, "hpc", &version, ACTOR).unwrap_err(),
            ops::define_label(
                &store,
                "hpc",
                LabelDef::default(),
                Expect::Hash(version),
                ACTOR,
            )
            .unwrap_err(),
        ];
        for error in errors {
            if version == shown {
                assert!(
                    matches!(error, OpError::Store(StoreError::Stale { path: p, current: Some(h) }) if p == path && h == current)
                );
            } else {
                assert!(matches!(
                    error,
                    OpError::Store(StoreError::TooLarge {
                        limit: MAX_DOC_BYTES
                    })
                ));
            }
        }
    }
    assert!(matches!(
        ops::define_label(&store, "hpc", LabelDef::default(), Expect::Any, ACTOR),
        Err(OpError::Store(StoreError::TooLarge {
            limit: MAX_DOC_BYTES
        }))
    ));
    assert_eq!(store.plan_head().unwrap(), expected.head);
    assert_eq!(
        store.list().unwrap(),
        expected.docs.into_iter().collect::<Vec<_>>()
    );
}

#[test]
fn offline_rename_keeps_the_new_carriers_old_label() {
    let (_a, a) = fixture("store-v12");
    let (_b, b) = fixture("store-v12");
    let id = "01M8RQKRF80000000000000001".parse().unwrap();
    let item = DocPath::item(&id);
    let base = bytes(&a, &item);
    let marker_path = DocPath::config();
    let config = bytes(&a, &marker_path);
    ops::rename_label(&a, "hpc", "work", &Hash::of(&config), ACTOR).unwrap();
    ops::set_labels(
        &b,
        &id,
        &["hpc".into()],
        &[],
        Expect::Hash(Hash::of(&base)),
        ACTOR,
    )
    .unwrap();
    for (path, ancestor, wanted) in [
        (&item, base, bytes(&b, &item)),
        (&marker_path, config, bytes(&a, &marker_path)),
    ] {
        let merged = merge3(
            path.kind(),
            Some(&ancestor),
            &bytes(&a, path),
            &bytes(&b, path),
        );
        assert!(merged.conflicts.is_empty());
        assert_eq!(merged.bytes, wanted);
        if path == &item {
            assert_eq!(Item::parse(&merged.bytes).unwrap().tags, ["hpc"]);
        } else {
            let config = StoreConfig::parse(&merged.bytes).unwrap();
            assert!(!config.labels.contains_key("hpc"));
            assert!(config.labels.contains_key("work"));
        }
    }
}

#[test]
fn offline_delete_keeps_a_concurrently_edited_definition() {
    let (_a, a) = fixture("store-v12");
    let (_b, b) = fixture("store-v12");
    let path = DocPath::config();
    let base = bytes(&a, &path);
    ops::delete_label(&a, "todo", &Hash::of(&base), ACTOR).unwrap();
    let def = LabelDef {
        description: Some("revised".into()),
        ..Default::default()
    };
    define(&b, "todo", def.clone()).unwrap();
    let deleted = bytes(&a, &path);
    let edited = bytes(&b, &path);
    let mut wanted = StoreConfig::parse(&deleted).unwrap();
    wanted.labels.insert("todo".into(), def);
    for (local, remote) in [(&deleted, &edited), (&edited, &deleted)] {
        let merged = merge3(path.kind(), Some(&base), local, remote);
        assert!(merged.conflicts.is_empty());
        assert_eq!(StoreConfig::parse(&merged.bytes).unwrap(), wanted);
    }
}
