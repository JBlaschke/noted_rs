use noted_core::{
    HitField, Index, ItemId, Store, TodoFilter, TodoSort, TodoView,
    index::{RefError, links},
};
use std::{fs, path::Path};

fn file_contents(root: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(file_contents(&path));
        } else {
            files.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    files
}

#[test]
fn legacy_summaries_round_trip_without_board_fields() {
    let (_dir, _store, index) = fixture("store-basic");
    for todo in index.entries().into_iter().filter_map(|e| e.todo.as_ref()) {
        let json = serde_json::to_value(todo).unwrap();
        assert!(json.get("rank").is_none() && json.get("waits_for").is_none());
        assert_eq!(
            &serde_json::from_value::<noted_core::index::TodoSummary>(json).unwrap(),
            todo
        );
    }
}

#[test]
fn fixture_board_labels_and_waiting_are_read_only() {
    let (dir, store, _) = fixture("store-v12");
    let before = file_contents(dir.path());
    let head = store.head_seq();
    let i = Index::build(&store).unwrap();
    let columns = store.config().unwrap().board.columns;
    let board = i.board(&columns);
    let expected = [
        (None, "01M8RQKX", ""),
        (Some("todo"), "01M8RQKT", "01M8RQKZ"),
        (Some("doing"), "01M8RQKS 01M8RQKV", ""),
        (Some("blocked"), "01M8RQKW", ""),
        (Some("done"), "", "01M8RQKY"),
    ];
    assert_eq!(board.columns.len(), expected.len());
    for (column, (label, open, closed)) in board.columns.iter().zip(expected) {
        assert_eq!(column.label.as_deref(), label);
        assert_eq!(column.open, ids(&i, open));
        assert_eq!(column.closed, ids(&i, closed));
        for id in column.open.iter().chain(&column.closed) {
            assert_eq!(i.column_of(id, &columns), Some(column.label.clone()));
        }
    }
    assert_eq!(
        i.column_of(&i.resolve("@operations").unwrap(), &columns),
        None
    );
    assert_eq!(
        i.column_of(&"00000000000000000000000000".parse().unwrap(), &columns),
        None
    );
    let expected = [
        ("blocked", 2, "01M8RQKV 01M8RQKW"),
        ("doing", 2, "01M8RQKS 01M8RQKV"),
        ("done", 1, "01M8RQKY"),
        ("hardware", 1, "01M8RQKW"),
        ("hpc", 2, "01M8RQKS 01M8RQKT 01M8RQM0"),
        ("reading", 0, "01M8RQM0"),
        ("todo", 2, "01M8RQKT 01M8RQKZ"),
    ];
    let labels = i.labels();
    assert_eq!(labels.len(), expected.len());
    for (usage, (name, todos, carriers)) in labels.iter().zip(expected) {
        let carriers = ids(&i, carriers);
        assert_eq!(
            (usage.name.as_str(), usage.items, usage.todos),
            (name, carriers.len(), todos)
        );
        assert_eq!(i.labelled(name), carriers);
    }
    for (prefix, current, waits, rank) in [
        (
            "01M8RQKS",
            Some("Provision Slurm account"),
            &[][..],
            Some("U"),
        ),
        ("01M8RQKT", Some("Request Okta PAM OPA"), &[], None),
        ("01M8RQKV", Some("Reinstall"), &["Test"], Some("k")),
        ("01M8RQKW", Some("Quote"), &[], None),
        ("01M8RQKX", Some("Done"), &[], None),
        ("01M8RQKY", None, &[], None),
        ("01M8RQKZ", Some("Done"), &[], None),
    ] {
        let todo = i
            .get(&i.resolve(prefix).unwrap())
            .unwrap()
            .todo
            .as_ref()
            .unwrap();
        assert_eq!(todo.current_stage.as_deref(), current);
        assert_eq!(todo.waits_for, waits);
        assert_eq!(todo.rank.as_ref().map(|r| r.as_str()), rank);
    }
    assert_eq!(store.head_seq(), head);
    assert_eq!(file_contents(dir.path()), before);
}

fn apply_and_compare(i: &mut Index, store: &Store, change: &noted_core::Change) {
    i.apply(store, change).unwrap();
    let fresh = Index::build(store).unwrap();
    let columns = store.config().unwrap().board.columns;
    assert_eq!(i.entries(), fresh.entries());
    assert_eq!(i.board(&columns), fresh.board(&columns));
    assert_eq!(i.labels(), fresh.labels());
    for label in fresh.labels() {
        assert_eq!(i.labelled(&label.name), fresh.labelled(&label.name));
    }
    for entry in fresh.entries() {
        assert_eq!(
            i.column_of(&entry.id, &columns),
            fresh.column_of(&entry.id, &columns)
        );
    }
}

fn write_item(i: &mut Index, store: &Store, id: ItemId, edit: impl FnOnce(&mut noted_core::Item)) {
    let path = noted_core::DocPath::item(&id);
    let (bytes, hash) = store.read(&path).unwrap().unwrap();
    let mut item = noted_core::Item::parse(&bytes).unwrap();
    edit(&mut item);
    let change = store
        .write(
            &path,
            &item.to_bytes(),
            noted_core::Expect::Hash(hash),
            "test",
        )
        .unwrap();
    apply_and_compare(i, store, &change);
}

#[test]
fn refresh_tracks_rank_closure_and_updated_ties() {
    use noted_core::{Expect, StageStatus, TodoState, ops};
    let (_dir, store, mut i) = fixture("store-v12");
    let columns = store.config().unwrap().board.columns;
    let [t1, t2, t3, t5, t6, t7]: [ItemId; 6] =
        ids(&i, "01M8RQKS 01M8RQKT 01M8RQKV 01M8RQKX 01M8RQKY 01M8RQKZ")
            .try_into()
            .unwrap();
    for id in [t2, t5, t6, t7] {
        write_item(&mut i, &store, id, |item| {
            item.tags = vec!["doing".into()];
            if id == t5 {
                item.todo.as_mut().unwrap().rank = Some("U".parse().unwrap());
            }
            if id == t6 || id == t7 {
                item.updated = "2099-01-01T00:00:00Z".parse().unwrap();
            }
            if id == t7 {
                item.todo.as_mut().unwrap().rank = Some("0".parse().unwrap());
            }
        });
    }
    assert_eq!(i.board(&columns).columns[2].open, [t1, t5, t3, t2]);
    for (status, closed) in [(StageStatus::Done, true), (StageStatus::NotStarted, false)] {
        let change = ops::set_stage(
            &store,
            &t5,
            "s60001",
            status,
            Expect::Hash(i.get(&t5).unwrap().hash),
            "test",
        )
        .unwrap();
        apply_and_compare(&mut i, &store, &change);
        let col = &i.board(&columns).columns[2];
        if closed {
            assert_eq!(col.closed, [t6, t7, t5]);
            assert_eq!(col.open, [t1, t3, t2]);
        } else {
            assert_eq!(col.open, [t1, t5, t3, t2]);
        }
    }
    for (id, cancelled, state) in [
        (t5, true, TodoState::Cancelled),
        (t5, false, TodoState::Open),
        (t6, true, TodoState::Cancelled),
        (t6, false, TodoState::Done),
    ] {
        let change = ops::set_cancelled(
            &store,
            &id,
            cancelled,
            Expect::Hash(i.get(&id).unwrap().hash),
            "test",
        )
        .unwrap();
        apply_and_compare(&mut i, &store, &change);
        assert_eq!(i.get(&id).unwrap().todo.as_ref().unwrap().state, state);
        let col = &i.board(&columns).columns[2];
        assert_eq!(col.closed.contains(&id), state != TodoState::Open);
        if state == TodoState::Open {
            assert_eq!(col.open, [t1, t5, t3, t2]);
        }
    }
}

#[test]
fn refresh_tracks_wait_names_and_lost_label_carriers() {
    let (dir, store, mut i) = fixture("store-v12");
    let id = i.resolve("01M8RQKT").unwrap();
    write_item(&mut i, &store, id, |item| {
        item.parent = Some("00000000000000000000000000".parse().unwrap());
        item.todo.as_mut().unwrap().stages[0].needs = vec!["s30003".into(), "s30002".into()];
    });
    // The canonical writer removes duplicates, so install the hand-edited bytes.
    let path = noted_core::DocPath::item(&id);
    let file = dir.path().join(path.as_str());
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("[\"hpc\", \"todo\"]", "[\"hpc\", \"todo\", \"hpc\"]");
    fs::write(file, text).unwrap();
    for change in store.reconcile().unwrap() {
        apply_and_compare(&mut i, &store, &change);
    }
    assert_eq!(i.get(&id).unwrap().tags, ["hpc", "hpc", "todo"]);
    assert_eq!(i.labelled("hpc"), ids(&i, "01M8RQKS 01M8RQM0 01M8RQKT"));
    let usage = i.labels().into_iter().find(|l| l.name == "hpc").unwrap();
    assert_eq!((usage.items, usage.todos), (3, 2));
    let summary = i.get(&id).unwrap().todo.as_ref().unwrap();
    assert_eq!(
        summary.current_stage.as_deref(),
        Some("Request Okta PAM OPA")
    );
    assert_eq!(
        summary.waits_for,
        ["Provision Slurm account", "Send welcome mail"]
    );
    write_item(&mut i, &store, id, |item| {
        item.todo.as_mut().unwrap().stages[1].needs.clear()
    });
    let summary = i.get(&id).unwrap().todo.as_ref().unwrap();
    assert_eq!(
        summary.current_stage.as_deref(),
        Some("Provision Slurm account")
    );
    assert!(summary.waits_for.is_empty());
}

#[test]
fn duplicate_stage_ids_keep_the_selected_rows_waits_after_hand_edits() {
    use noted_core::{
        DocPath, Item, Stage,
        StageStatus::{Done, NotStarted},
    };

    let (dir, store, mut index) = fixture("store-v12");
    let id = index.resolve("01M8RQKT").unwrap();
    let file = dir.path().join(DocPath::item(&id).as_str());
    let mut item = Item::parse(&fs::read(&file).unwrap()).unwrap();
    for (rows, named_waits, selected_waits) in [
        (
            [
                ("shared", "first", Done, Some("gate01")),
                ("shared", "second", NotStarted, Some("done01")),
                ("gate01", "gate", NotStarted, None),
                ("done01", "done", Done, None),
            ],
            &["gate"][..],
            &[][..],
        ),
        (
            [
                ("shared", "first", Done, None),
                ("shared", "second", NotStarted, Some("gate01")),
                ("gate01", "gate", NotStarted, Some("other1")),
                ("other1", "other", NotStarted, Some("gate01")),
            ],
            &[],
            &["gate"],
        ),
    ] {
        let todo = item.todo.as_mut().unwrap();
        todo.stages = rows
            .into_iter()
            .map(|(id, name, status, need)| {
                let mut stage = Stage::new(name);
                stage.id = id.into();
                stage.status = status;
                stage.needs = need.into_iter().map(String::from).collect();
                stage
            })
            .collect();
        assert_eq!(
            noted_core::graph::waiting_for(todo, "shared")
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            named_waits
        );
        fs::write(&file, item.to_bytes()).unwrap();
        for change in store.reconcile().unwrap() {
            apply_and_compare(&mut index, &store, &change);
        }
        let summary = index.get(&id).unwrap().todo.as_ref().unwrap();
        assert_eq!(summary.current_stage.as_deref(), Some("second"));
        assert_eq!(summary.waits_for, selected_waits);
    }
}

fn copy_tree(src: &Path, dst: &Path) {
    for entry in fs::read_dir(src).unwrap() {
        let e = entry.unwrap();
        let dest = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            fs::create_dir(&dest).unwrap();
            copy_tree(&e.path(), &dest);
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn fixture(name: &str) -> (tempfile::TempDir, Store, Index) {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
        dir.path(),
    );
    let store = Store::open(dir.path()).unwrap();
    let index = Index::build(&store).unwrap();
    (dir, store, index)
}

fn ids(index: &Index, prefixes: &str) -> Vec<ItemId> {
    prefixes
        .split_whitespace()
        .map(|s| index.resolve(s).unwrap())
        .collect()
}

fn check_nodes(index: &Index, nodes: &[(&str, &str, [u32; 4])]) {
    assert_eq!(index.entries().len(), nodes.len());
    for &(prefix, children, counts) in nodes {
        let id = index.resolve(prefix).unwrap();
        assert_eq!(index.children(&id), ids(index, children));
        let p = index.rollup(&id);
        assert_eq!(
            [p.done, p.total, p.in_progress, p.blocked],
            counts,
            "{prefix}"
        );
    }
}

fn check_views(index: &Index, expected: [&str; 6]) {
    use TodoView::*;
    for (view, prefixes) in [Active, Blocked, Open, Done, Cancelled, All]
        .into_iter()
        .zip(expected)
    {
        assert_eq!(
            index.todos(&TodoFilter {
                view,
                sort: TodoSort::Tree,
                ..TodoFilter::default()
            }),
            ids(index, prefixes)
        );
    }
}

#[test]
fn basic_tree_counts_and_views() {
    let (_dir, _store, i) = fixture("store-basic");
    assert!(i.lost().is_empty() && i.unreadable().is_empty());
    assert_eq!(i.roots(), ids(&i, "01M6DN 01M6PD0 01M9FF"));
    check_nodes(
        &i,
        &[
            ("01M6DN", "01M6DP 01M8S1", [8, 15, 2, 2]),
            ("01M6DP", "01M9SY 01M9DE 01M7Q2", [7, 12, 1, 1]),
            ("01M9SY", "01M9SZ", [1, 4, 1, 0]),
            ("01M9SZ", "", [0; 4]),
            ("01M9DE", "", [2, 4, 0, 1]),
            ("01M7Q2", "", [4, 4, 0, 0]),
            ("01M8S1", "01M8XT", [1, 3, 1, 1]),
            ("01M8XT", "", [0; 4]),
            ("01M6PD0", "01M6PDA7 01M6PDAC", [0; 4]),
            ("01M6PDA7", "", [0; 4]),
            ("01M6PDAC", "", [0; 4]),
            ("01M9FF", "", [0, 1, 0, 0]),
        ],
    );
    check_views(
        &i,
        [
            "01M9SY 01M8S1",
            "01M9DE",
            "01M9SY 01M9DE 01M8S1 01M9FF",
            "01M7Q2",
            "01M8XT",
            "01M9SY 01M9DE 01M7Q2 01M8S1 01M8XT 01M9FF",
        ],
    );
    assert_eq!(
        i.todos(&TodoFilter::default()),
        ids(&i, "01M9SY 01M8S1 01M9DE 01M9FF")
    );
    assert_eq!(
        i.ancestors(&i.resolve("01M9SZ").unwrap()),
        ids(&i, "01M6DN 01M6DP 01M9SY")
    );
}

#[test]
fn damaged_tree_counts_and_views() {
    let (_dir, _store, i) = fixture("store-damaged");
    assert_eq!(i.roots(), ids(&i, "01M7W37"));
    assert_eq!(i.lost(), ids(&i, "01M7YR 01M81E 01M81G 01M83P"));
    let bad: Vec<_> = i
        .unreadable()
        .iter()
        .map(|u| u.path.item_id().unwrap().to_string()[..10].to_owned())
        .collect();
    assert_eq!(bad, ["01M86CH475", "01M86FYZEZ", "01M86KCVBV"]);
    check_nodes(
        &i,
        &[
            ("01M7W37", "01M7W4 01M88Y 01M892", [3, 5, 0, 0]),
            ("01M7W4", "", [0, 1, 0, 0]),
            ("01M88Y", "", [2, 2, 0, 0]),
            ("01M892", "", [1, 2, 0, 0]),
            ("01M7YR", "01M7YT", [1, 2, 1, 0]),
            ("01M7YT", "", [1, 2, 1, 0]),
            ("01M81E", "01M81K", [0; 4]),
            ("01M81K", "", [0; 4]),
            ("01M81G", "", [0; 4]),
            ("01M83P", "", [0; 4]),
        ],
    );
    check_views(
        &i,
        [
            "01M7YT",
            "",
            "01M7W4 01M892 01M7YT",
            "01M88Y",
            "",
            "01M7W4 01M88Y 01M892 01M7YT",
        ],
    );
    for lost in i.lost() {
        assert!(i.ancestors(lost).is_empty());
    }
    assert_eq!(
        i.ancestors(&i.resolve("01M81K").unwrap()),
        ids(&i, "01M81E")
    );
    for (a, b) in [("01M81E", "01M81G"), ("01M81G", "01M81E")] {
        assert_eq!(i.backlinks(&i.resolve(a).unwrap()), ids(&i, b));
    }
}

#[test]
fn todo_filters_and_updated_order() {
    let (_dir, _store, i) = fixture("store-basic");
    let mut filter = TodoFilter {
        view: TodoView::All,
        tag: Some("onboarding".into()),
        workflow: Some("new-user-account".into()),
        text: Some("NEW USER".into()),
        sort: TodoSort::Updated,
    };
    let todos = i.todos(&filter);
    assert_eq!(todos.len(), 3);
    assert!(
        todos
            .windows(2)
            .all(|pair| i.get(&pair[0]).unwrap().updated >= i.get(&pair[1]).unwrap().updated)
    );
    filter.text = Some("HoPpEr".into());
    assert_eq!(i.todos(&filter), ids(&i, "01M9DE"));
    filter.workflow = Some("simple".into());
    assert!(i.todos(&filter).is_empty());
    filter.workflow = None;
    filter.tag = Some("reading".into());
    assert!(i.todos(&filter).is_empty());
}

#[test]
fn links_search_and_references() {
    let (_dir, _store, i) = fixture("store-basic");
    let onboarding = i.resolve("01m6dp").unwrap();
    assert_eq!(
        i.resolve(&onboarding.to_string().to_lowercase()),
        Ok(onboarding)
    );
    assert_eq!(i.resolve("@BOARDING"), Ok(onboarding));
    assert_eq!(i.resolve("@policy SLURM"), i.resolve("01M6PDA7"));
    assert!(matches!(i.resolve("01M6P"), Err(RefError::TooShort(_))));
    for q in ["@", "@missing", "000000"] {
        assert!(matches!(i.resolve(q), Err(RefError::NotFound(_))));
    }
    assert!(
        matches!(i.resolve("01M6PD"),Err(RefError::Ambiguous{candidates,..}) if candidates == ids(&i,"01M6PD0 01M6PDA7 01M6PDAC"))
    );
    assert!(
        matches!(i.resolve("@user new"),Err(RefError::Ambiguous{candidates,..}) if candidates.len()==3)
    );
    assert_eq!(i.backlinks(&onboarding), ids(&i, "01M6DN 01M9SY"));
    assert_eq!(i.links(&onboarding), ids(&i, "01M6PDA7"));
    let broken = "01M3VNBWX1GF2843HFHAGFV84E".parse().unwrap();
    assert!(i.get(&broken).is_none());
    let storage = i.resolve("01M6PDAC").unwrap();
    assert_eq!(i.links(&storage), [i.resolve("01M9SY").unwrap(), broken]);
    assert_eq!(i.backlinks(&broken), [storage]);
    let body = format!(
        "`<noted:{broken}>`\n\n```\n<noted:{broken}>\n```\n\n<noted:{onboarding}> [again](noted:{onboarding}) [bad](noted:oops) <http://example.test> [again](http://example.test) <https://example.test>"
    );
    let extracted = links::extract(&body);
    assert_eq!(extracted.items, [onboarding]);
    assert_eq!(
        extracted.urls,
        ["http://example.test", "https://example.test"]
    );
    assert_eq!(i.search("clstrops", 1)[0].field, HitField::Title);
    assert!(
        i.search("HPC", 20)
            .iter()
            .any(|h| h.field == HitField::Tag && h.snippet.as_deref() == Some("hpc"))
    );
    let hits = i.search("slurm", 100);
    assert_eq!(hits[0].field, HitField::Title);
    assert!(
        hits.iter()
            .any(|h| h.field == HitField::Body && h.snippet.as_ref().unwrap().contains("slurm"))
    );
    assert!(i.search("", 1).is_empty() && i.search("slurm", 0).is_empty());
}

#[test]
fn apply_tracks_moves_bad_identity_read_errors_and_deletions() {
    use noted_core::{DocPath, Expect, FormatError, Item};
    let (dir, store, mut index) = fixture("store-basic");
    let chapter = index.resolve("01M9FF").unwrap();
    let cancelled = index.resolve("01M8XT").unwrap();
    let chapter_path = DocPath::item(&chapter);
    let file = dir.path().join(chapter_path.as_str());
    let (bytes, hash) = store.read(&chapter_path).unwrap().unwrap();
    let mut item = Item::parse(&bytes).unwrap();
    item.parent = Some(cancelled);
    let change = store
        .write(&chapter_path, &item.to_bytes(), Expect::Hash(hash), "test")
        .unwrap();
    index.apply(&store, &change).unwrap();
    assert_eq!(index.rollup(&cancelled).total, 1);
    assert_eq!(index.children(&cancelled), [chapter]);
    let other = index.resolve("01M6DN").unwrap();
    item.id = other;
    fs::write(&file, item.to_bytes()).unwrap();
    index.apply(&store, &change).unwrap();
    assert_eq!(index.get(&other).unwrap().title, "Cluster operations");
    assert!(index.get(&chapter).is_none());
    let bad = &index.unreadable()[0];
    assert_eq!(bad.path, chapter_path);
    assert!(matches!(&bad.error, FormatError::Field{key,..} if key=="id"));
    fs::write(
        &file,
        vec![0u8; noted_core::limits::MAX_DOC_BYTES as usize + 1],
    )
    .unwrap();
    index.apply(&store, &change).unwrap();
    assert_eq!(index.unreadable()[0].path, chapter_path);
    assert!(index.children(&cancelled).is_empty());
    fs::remove_file(file).unwrap();
    index.apply(&store, &change).unwrap();
    assert!(index.unreadable().is_empty() && index.links(&chapter).is_empty());
    assert_eq!(index.entries().len(), 11);
}
