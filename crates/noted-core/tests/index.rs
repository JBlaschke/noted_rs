use noted_core::{
    HitField, Index, ItemId, Store, TodoFilter, TodoSort, TodoView,
    index::{RefError, links},
};
use std::{fs, path::Path};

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
