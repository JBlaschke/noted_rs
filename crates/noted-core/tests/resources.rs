//! `ops::edit_resource` on links (`docs/DESIGN.md` §5.4 "Resources (v1.3)", §11 case WP-145).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use noted_core::limits::MAX_TITLE_CHARS;
use noted_core::ops::{self, OpError, ResourcePatch};
use noted_core::{DocPath, Expect, Hash, Item, ItemId, Store, StoreError};
use tempfile::TempDir;

const ACTOR: &str = "resource-test";
const LOVELACE: &str = "01M9SY6DNVZS8JAG15ZS5YMNRZ";
const CHAPTER: &str = "01M9FFQXW3BXVFA0N05TY65W3N";
const V12_LOVELACE: &str = "01M8RQKSEG0000000000000002";
const ARCHIVED: &str = "r8c1dn";
const PLAIN: &str = "j2v6ys";
const BLOB: &str = "4c3a0d1273d48bc09510b822cd326ac1a29604d65beb72f5d29b1b8727f62a78";

type Files = BTreeMap<PathBuf, Vec<u8>>;

// Every file of the store, the journal and the lock files included.
fn files(root: &Path) -> Files {
    fn walk(root: &Path, sub: &Path, out: &mut Files) {
        for entry in fs::read_dir(root.join(sub)).unwrap() {
            let entry = entry.unwrap();
            let rel = sub.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                walk(root, &rel, out);
            } else {
                out.insert(rel, fs::read(entry.path()).unwrap());
            }
        }
    }
    let mut out = Files::new();
    walk(root, Path::new(""), &mut out);
    out
}

fn fixture(name: &str) -> (TempDir, Store) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    let dir = tempfile::tempdir().unwrap();
    for (rel, bytes) in files(&source) {
        let dest = dir.path().join(rel);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, bytes).unwrap();
    }
    let store = Store::open(dir.path()).unwrap();
    (dir, store)
}

fn id(s: &str) -> ItemId {
    s.parse().unwrap()
}

fn seen(s: &Store, id: &ItemId) -> Expect {
    Expect::Hash(ops::load_item(s, id).unwrap().1)
}

fn item(s: &Store, id: &ItemId) -> Item {
    ops::load_item(s, id).unwrap().0
}

fn patch(url: Option<&str>, title: Option<Option<&str>>) -> ResourcePatch {
    ResourcePatch {
        url: url.map(str::to_owned),
        title: title.map(|t| t.map(str::to_owned)),
    }
}

// The paths of the synced files whose bytes differ, appear or vanish; the journal is read
// through `changes_since`.
fn changed(before: &Files, after: &Files) -> Vec<String> {
    before
        .keys()
        .chain(after.keys())
        .filter(|p| !p.starts_with(".noted") && before.get(*p) != after.get(*p))
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn invalid_keys(error: OpError) -> Vec<String> {
    match error {
        OpError::Invalid(problems) => problems.into_iter().map(|p| p.key).collect(),
        other => panic!("expected Invalid, got {other}"),
    }
}

// Runs a refused edit, checks that no byte of the store changed and returns the error.
fn refused(s: &Store, item: &ItemId, resource: &str, p: ResourcePatch) -> OpError {
    let before = files(s.dir());
    let expect = seen(s, item);
    let error = ops::edit_resource(s, item, resource, p, expect, ACTOR).unwrap_err();
    assert_eq!(files(s.dir()), before, "a refusal wrote files: {error}");
    error
}

#[test]
fn address_and_title_change_in_one_write_of_one_path() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let path = DocPath::item(&lovelace);
    let before = files(s.dir());
    let original = String::from_utf8(
        before[Path::new("items").join(format!("{LOVELACE}.md")).as_path()].clone(),
    )
    .unwrap();
    let head = s.plan_head().unwrap();
    let old = item(&s, &lovelace);

    let change = ops::edit_resource(
        &s,
        &lovelace,
        PLAIN,
        patch(
            Some("https://example.org/hpc/new-checklist"),
            Some(Some("Onboarding checklist")),
        ),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap()
    .expect("a change");

    let after = files(s.dir());
    assert_eq!(changed(&before, &after), [path.as_str().to_owned()]);
    let page = s.changes_since(head, 10).unwrap();
    assert_eq!(page.changes.len(), 1, "one item and no event line");
    assert_eq!(page.changes[0], change);
    assert_eq!(change.path, path);
    assert_eq!(change.actor, ACTOR);
    let (bytes, hash) = s.read(&path).unwrap().unwrap();
    assert_eq!(change.hash, Some(hash));

    let now = Item::parse(&bytes).unwrap();
    assert!(now.validate().is_empty());
    let edited = now.resource(PLAIN).unwrap();
    assert_eq!(edited.url, "https://example.org/hpc/new-checklist");
    assert_eq!(edited.title.as_deref(), Some("Onboarding checklist"));
    assert_eq!(edited.note, old.resource(PLAIN).unwrap().note);
    assert_eq!(now.resource(ARCHIVED), old.resource(ARCHIVED));
    let expected = original
        .replace(
            "url = \"https://example.org/hpc/onboarding-checklist\"\n",
            "url = \"https://example.org/hpc/new-checklist\"\ntitle = \"Onboarding checklist\"\n",
        )
        .replacen(
            "updated = \"2026-12-14T10:02:11Z\"",
            &format!("updated = \"{:.0}\"", now.updated),
            1,
        );
    assert_eq!(String::from_utf8(bytes).unwrap(), expected);
}

#[test]
fn a_stale_hash_is_stale_and_writes_nothing() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let seen_hash = seen(&s, &lovelace);
    ops::set_resource_note(
        &s,
        &lovelace,
        PLAIN,
        Some("changed meanwhile".into()),
        seen_hash,
        ACTOR,
    )
    .unwrap();
    let before = files(s.dir());
    for p in [
        patch(Some("https://example.org/other"), Some(Some("x"))),
        patch(None, Some(None)),
        ResourcePatch::default(),
    ] {
        let error = ops::edit_resource(&s, &lovelace, PLAIN, p, seen_hash, ACTOR).unwrap_err();
        assert!(error.is_stale(), "{error}");
        assert!(matches!(
            error,
            OpError::Store(StoreError::Stale { ref path, current: Some(_) })
                if *path == DocPath::item(&lovelace)
        ));
    }
    assert_eq!(files(s.dir()), before);
}

#[test]
fn an_unknown_resource_id_is_refused_and_writes_nothing() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    for resource in ["nope00", "", "R8C1DN"] {
        let error = refused(
            &s,
            &lovelace,
            resource,
            patch(Some("https://example.org/x"), Some(Some("t"))),
        );
        assert!(
            matches!(&error, OpError::UnknownResource { item, resource: r }
                if *item == lovelace && r == resource),
            "{error}"
        );
        assert!(!error.is_stale());
    }
    // The id of a resource of another item is unknown here.
    let error = refused(&s, &lovelace, "u7b3fa", patch(None, Some(None)));
    assert!(matches!(error, OpError::UnknownResource { .. }));
    let error = ops::edit_resource(
        &s,
        &id("01M9SZEPVB79946KQNSEW3Y8Y4"),
        PLAIN,
        ResourcePatch::default(),
        Expect::Any,
        ACTOR,
    )
    .unwrap_err();
    assert!(matches!(error, OpError::UnknownResource { .. }));
}

#[test]
fn an_address_that_is_not_an_http_url_is_invalid_with_the_key_of_the_url() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let bad = [
        "",
        "has a space",
        "https://example.org/a b",
        "https://example.org/a\tb",
        "https://example.org/a\nb",
        "https://example.org/\u{7}",
        "https://example.org/\u{7f}",
        "javascript:alert(1)",
        "javascript://example.org/%0aalert(1)",
        "ftp://example.org/file",
        "file:///etc/passwd",
        "data:text/html,x",
        "example.org/page",
        "/relative/path",
        "https://",
        " https://example.org/",
        "https://example.org/ ",
        "https://example.org/%zz",
    ];
    for url in bad {
        // The plain link is the second resource of the item: `resources[1]`.
        let error = refused(&s, &lovelace, PLAIN, patch(Some(url), None));
        assert_eq!(invalid_keys(error), ["resources[1].url"], "{url:?}");
        let error = refused(&s, &lovelace, ARCHIVED, patch(Some(url), Some(Some("t"))));
        assert_eq!(invalid_keys(error), ["resources[0].url"], "{url:?}");
    }
    let chapter = id(CHAPTER);
    let error = refused(&s, &chapter, "u7b3fa", patch(Some("javascript:x"), None));
    assert_eq!(invalid_keys(error), ["resources[0].url"]);
    for url in [
        "http://example.org/",
        "HTTPS://example.org/a?b=c#d",
        "https://example.org:8080/%20x",
    ] {
        let expect = seen(&s, &lovelace);
        let change =
            ops::edit_resource(&s, &lovelace, PLAIN, patch(Some(url), None), expect, ACTOR)
                .unwrap();
        assert!(change.is_some(), "{url}");
        assert_eq!(item(&s, &lovelace).resource(PLAIN).unwrap().url, url);
    }
}

#[test]
fn a_patch_that_equals_what_is_stored_writes_nothing() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let before = files(s.dir());
    let head = s.plan_head().unwrap();
    let old = item(&s, &lovelace);
    let archived = old.resource(ARCHIVED).unwrap().clone();
    let plain = old.resource(PLAIN).unwrap().clone();
    assert_eq!(plain.title, None);

    let cases = [
        (ARCHIVED, ResourcePatch::default()),
        (ARCHIVED, patch(Some(&archived.url), None)),
        (ARCHIVED, patch(None, Some(Some("sacctmgr manual")))),
        (
            ARCHIVED,
            patch(Some(&archived.url), Some(Some("sacctmgr manual"))),
        ),
        (PLAIN, ResourcePatch::default()),
        (PLAIN, patch(None, Some(None))),
        (PLAIN, patch(None, Some(Some("")))),
        (PLAIN, patch(None, Some(Some("  \t ")))),
        (PLAIN, patch(Some(&plain.url), Some(None))),
    ];
    for (resource, p) in cases {
        for expect in [seen(&s, &lovelace), Expect::Any] {
            let result =
                ops::edit_resource(&s, &lovelace, resource, p.clone(), expect, ACTOR).unwrap();
            assert!(result.is_none(), "{resource} {p:?}");
        }
    }
    let after = files(s.dir());
    assert_eq!(after, before, "the bytes of every file, the journal too");
    assert!(changed(&before, &after).is_empty());
    assert_eq!(s.plan_head().unwrap(), head);
    assert_eq!(s.changes_since(head, 10).unwrap().changes, []);
    let now = item(&s, &lovelace);
    assert_eq!(now.updated, old.updated);
    assert_eq!(now, old);
}

#[test]
fn a_no_op_with_a_stale_hash_is_still_stale() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let seen_hash = seen(&s, &lovelace);
    ops::set_resource_note(&s, &lovelace, PLAIN, None, seen_hash, ACTOR).unwrap();
    let error = ops::edit_resource(
        &s,
        &lovelace,
        PLAIN,
        ResourcePatch::default(),
        seen_hash,
        ACTOR,
    )
    .unwrap_err();
    assert!(error.is_stale(), "{error}");
}

#[test]
fn a_new_address_removes_the_archived_copy_and_leaves_the_blob() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let blob: Hash = BLOB.parse().unwrap();
    assert_eq!(
        item(&s, &lovelace).resource(ARCHIVED).unwrap().archive,
        Some(blob)
    );
    assert!(s.has_blob(&blob));
    let before = files(s.dir());

    let change = ops::edit_resource(
        &s,
        &lovelace,
        ARCHIVED,
        patch(Some("https://slurm.schedmd.com/sacctmgr_new.html"), None),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap();
    assert!(change.is_some());

    let r = item(&s, &lovelace).resource(ARCHIVED).unwrap().clone();
    assert_eq!(r.url, "https://slurm.schedmd.com/sacctmgr_new.html");
    assert_eq!(r.archive, None);
    assert_eq!(r.archived_at, None);
    assert_eq!(r.title.as_deref(), Some("sacctmgr manual"));
    let text = String::from_utf8(s.read(&DocPath::item(&lovelace)).unwrap().unwrap().0).unwrap();
    assert!(!text.contains("archive ="), "{text}");
    assert!(!text.contains("archived_at"), "{text}");
    assert!(!text.contains(BLOB), "{text}");
    assert!(s.has_blob(&blob));
    let after = files(s.dir());
    assert_eq!(
        changed(&before, &after),
        [DocPath::item(&lovelace).as_str().to_owned()]
    );
    for (path, bytes) in &before {
        if path.starts_with("blobs") {
            assert_eq!(after.get(path), Some(bytes), "{path:?}");
        }
    }
}

#[test]
fn a_title_edit_alone_keeps_the_archived_copy() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let old = item(&s, &lovelace).resource(ARCHIVED).unwrap().clone();
    let url = old.url.clone();
    // The same address with a new title is not a new address.
    ops::edit_resource(
        &s,
        &lovelace,
        ARCHIVED,
        patch(Some(&url), Some(Some("The sacctmgr manual"))),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap()
    .expect("a change");
    let r = item(&s, &lovelace).resource(ARCHIVED).unwrap().clone();
    assert_eq!(r.title.as_deref(), Some("The sacctmgr manual"));
    assert_eq!((r.archive, r.archived_at), (old.archive, old.archived_at));
}

#[test]
fn a_title_of_blanks_removes_the_title_of_a_link() {
    for removal in [None, Some(""), Some("  "), Some(" \t ")] {
        let (_dir, s) = fixture("store-basic");
        let lovelace = id(LOVELACE);
        let before = files(s.dir());
        let old = item(&s, &lovelace).resource(ARCHIVED).unwrap().clone();
        assert!(old.title.is_some());
        ops::edit_resource(
            &s,
            &lovelace,
            ARCHIVED,
            patch(None, Some(removal)),
            seen(&s, &lovelace),
            ACTOR,
        )
        .unwrap()
        .expect("a change");
        let now = item(&s, &lovelace).resource(ARCHIVED).unwrap().clone();
        assert_eq!(now.title, None, "{removal:?}");
        assert_eq!(now.url, old.url);
        assert_eq!(
            (now.archive, now.archived_at),
            (old.archive, old.archived_at)
        );
        let text =
            String::from_utf8(s.read(&DocPath::item(&lovelace)).unwrap().unwrap().0).unwrap();
        assert!(!text.contains("sacctmgr manual"), "{text}");
        assert_eq!(
            changed(&before, &files(s.dir())),
            [DocPath::item(&lovelace).as_str().to_owned()]
        );
    }
}

#[test]
fn a_title_is_one_line_of_at_most_200_characters() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let too_long = "x".repeat(MAX_TITLE_CHARS + 1);
    let multibyte_too_long = "é".repeat(MAX_TITLE_CHARS + 1);
    for title in [
        too_long.as_str(),
        multibyte_too_long.as_str(),
        "two\nlines",
        "two\r\nlines",
        "carriage\rreturn",
        "\nleading",
    ] {
        let error = refused(&s, &lovelace, ARCHIVED, patch(None, Some(Some(title))));
        assert_eq!(invalid_keys(error), ["resources[0].title"], "{title:?}");
        let error = refused(
            &s,
            &lovelace,
            PLAIN,
            patch(Some("https://example.org/ok"), Some(Some(title))),
        );
        assert_eq!(invalid_keys(error), ["resources[1].title"], "{title:?}");
    }
    for title in ["x".repeat(MAX_TITLE_CHARS), "é".repeat(MAX_TITLE_CHARS)] {
        ops::edit_resource(
            &s,
            &lovelace,
            ARCHIVED,
            patch(None, Some(Some(&title))),
            seen(&s, &lovelace),
            ACTOR,
        )
        .unwrap()
        .expect("a change");
        assert_eq!(
            item(&s, &lovelace)
                .resource(ARCHIVED)
                .unwrap()
                .title
                .as_deref(),
            Some(title.as_str())
        );
    }
}

#[test]
fn a_refusal_of_one_field_applies_none_of_the_patch() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let error = refused(
        &s,
        &lovelace,
        ARCHIVED,
        patch(Some("https://example.org/fine"), Some(Some("a\nb"))),
    );
    assert_eq!(invalid_keys(error), ["resources[0].title"]);
    let error = refused(
        &s,
        &lovelace,
        ARCHIVED,
        patch(Some("not a url"), Some(Some("fine"))),
    );
    assert_eq!(invalid_keys(error), ["resources[0].url"]);
}

#[test]
fn exactly_one_path_is_written_and_no_other_resource_or_item_changes() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let before = files(s.dir());
    let head = s.plan_head().unwrap();
    let old = item(&s, &lovelace);
    assert!(
        before.contains_key(
            Path::new("items")
                .join(format!("{LOVELACE}.events.jsonl"))
                .as_path()
        ),
        "the item has an event log that must stay as it is"
    );

    ops::edit_resource(
        &s,
        &lovelace,
        ARCHIVED,
        patch(Some("https://example.org/moved"), Some(Some("Moved"))),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap()
    .expect("a change");

    let after = files(s.dir());
    assert_eq!(changed(&before, &after), [format!("items/{LOVELACE}.md")]);
    let page = s.changes_since(head, 10).unwrap();
    assert_eq!(
        page.changes
            .iter()
            .map(|c| c.path.clone())
            .collect::<Vec<_>>(),
        [DocPath::item(&lovelace)]
    );
    assert_eq!(
        after[Path::new("items")
            .join(format!("{LOVELACE}.events.jsonl"))
            .as_path()],
        before[Path::new("items")
            .join(format!("{LOVELACE}.events.jsonl"))
            .as_path()]
    );

    let now = item(&s, &lovelace);
    assert_eq!(now.resource(PLAIN), old.resource(PLAIN));
    assert_eq!(now.resources.len(), old.resources.len());
    assert_eq!(
        now.resources.iter().map(|r| &r.id).collect::<Vec<_>>(),
        old.resources.iter().map(|r| &r.id).collect::<Vec<_>>(),
        "the order of the resources is kept"
    );
    assert_eq!(
        (
            &now.title,
            &now.tags,
            &now.todo,
            &now.body,
            &now.position,
            &now.created
        ),
        (
            &old.title,
            &old.tags,
            &old.todo,
            &old.body,
            &old.position,
            &old.created
        )
    );
}

#[test]
fn an_edit_in_a_schema_2_store_writes_the_item_alone_and_keeps_the_note() {
    let (_dir, s) = fixture("store-v12");
    let lovelace = id(V12_LOVELACE);
    let before = files(s.dir());
    let head = s.plan_head().unwrap();
    let old = item(&s, &lovelace).resource("ref001").unwrap().clone();
    assert!(old.note.as_deref().unwrap().contains('\n'));

    ops::edit_resource(
        &s,
        &lovelace,
        "ref001",
        patch(
            Some("https://example.invalid/onboarding-v2"),
            Some(Some("Guide")),
        ),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap()
    .expect("a change");

    let after = files(s.dir());
    assert_eq!(
        changed(&before, &after),
        [format!("items/{V12_LOVELACE}.md")]
    );
    assert_eq!(
        after[Path::new("noted.toml")],
        before[Path::new("noted.toml")]
    );
    let page = s.changes_since(head, 10).unwrap();
    assert_eq!(page.changes.len(), 1);
    assert_eq!(page.changes[0].path, DocPath::item(&lovelace));
    let now = item(&s, &lovelace).resource("ref001").unwrap().clone();
    assert_eq!(now.url, "https://example.invalid/onboarding-v2");
    assert_eq!(now.title.as_deref(), Some("Guide"));
    assert_eq!(now.note, old.note);
}
