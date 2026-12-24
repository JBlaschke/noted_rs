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
    // M11: blanks, control characters, `%zz` and the like inside the path, query or fragment are
    // rewritten (see `a_pasted_address_is_stored_as_a_browser_would_encode_it` in `item.rs`);
    // what is refused is what the rewrite leaves wrong: the scheme and the authority, and an
    // address with no `://`.
    let bad = [
        "",
        "   ",
        "has a space",
        "javascript:alert(1)",
        "javascript://example.org/%0aalert(1)",
        "ftp://example.org/file",
        "file:///etc/passwd",
        "data:text/html,x",
        "example.org/page",
        "/relative/path",
        "https://",
        "https:// example.org/",
        "https://exa mple.org/",
        "https://exa\u{7}mple.org/",
        "https://example.org:80a/x",
        "https://example.org:65536/x",
        "https://host\\path",
        "https://exa{mple.org/",
        "https://a@b@example.org/",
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

// ---- M11 (WP-151): an address is stored as a browser spells it -------------------------------

const TOKEN: &str = "FAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKE";

// The shape of an address that "copy link" of a browser's address bar gives: a JSON object in
// the query, about 900 characters, all of it fake (host `example.org`, a made-up token).
fn long_raw() -> String {
    let token = &TOKEN[..64];
    let mut url = format!(
        "https://example.org/science/workflows?region=xx-test-1&configoverride={{\"features\":{{\"env\":\"preprod\",\"inputConfigUrl\":\"https://storage.example.org/p/{token}/n/ns/b/previews/o/plugins/demo/config.json\",\"localUrl\":\"https://storage.example.org/p/{token}/n/ns/b/previews/o/plugins/demo/en.json\",\"enable-feature\":true,\"compatMode\":\"false\",\"cliVersion\":\"4.1.14\""
    );
    let mut n = 0;
    while url.len() < 900 {
        url.push_str(&format!(",\"flag-{n}\":false"));
        n += 1;
    }
    url.push_str("}}");
    url
}

fn long_stored(raw: &str) -> String {
    raw.replace('{', "%7B")
        .replace('}', "%7D")
        .replace('"', "%22")
}

fn add(s: &Store, item: &ItemId, url: &str) -> Result<(String, noted_core::Change), OpError> {
    ops::add_resource(
        s,
        item,
        ops::NewResource {
            url: url.into(),
            title: Some("pasted".into()),
            note: None,
        },
        seen(s, item),
        ACTOR,
    )
}

#[test]
fn add_resource_stores_a_pasted_address_encoded_in_one_write_of_one_path() {
    let raw = long_raw();
    assert!(raw.len() >= 900, "{}", raw.len());
    for fixture_name in ["store-basic", "store-v12"] {
        let (_dir, s) = fixture(fixture_name);
        let lovelace = id(if fixture_name == "store-basic" {
            LOVELACE
        } else {
            V12_LOVELACE
        });
        let before = files(s.dir());
        let head = s.plan_head().unwrap();
        let count = item(&s, &lovelace).resources.len();

        let (rid, change) = add(&s, &lovelace, &format!("  {raw}\n")).unwrap();

        let after = files(s.dir());
        assert_eq!(
            changed(&before, &after),
            [format!("items/{lovelace}.md")],
            "{fixture_name}"
        );
        let page = s.changes_since(head, 10).unwrap();
        assert_eq!(page.changes, [change]);
        let (bytes, _) = s.read(&DocPath::item(&lovelace)).unwrap().unwrap();
        let now = Item::parse(&bytes).unwrap();
        assert!(now.validate().is_empty(), "{:?}", now.validate());
        assert_eq!(now.to_bytes(), bytes);
        assert_eq!(now.resources.len(), count + 1);
        let added = now.resource(&rid).unwrap();
        assert_eq!(added.url, long_stored(&raw));
        assert_eq!(added.title.as_deref(), Some("pasted"));
        assert!(!added.url.contains(['{', '}', '"', ' ']));
    }
}

#[test]
fn add_resource_rewrites_each_character_the_validator_refuses() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let rows = [
        ("https://example.org/a b", "https://example.org/a%20b"),
        ("https://example.org/a\tb\nc", "https://example.org/abc"),
        (
            "\u{a0}https://example.org/x\u{2003}",
            "https://example.org/x",
        ),
        (
            "https://example.org/?q=\"<>`{}|^\\",
            "https://example.org/?q=%22%3C%3E%60%7B%7D%7C%5E%5C",
        ),
        ("https://example.org/#a b", "https://example.org/#a%20b"),
        ("https://example.org/50%", "https://example.org/50%25"),
        ("https://example.org/%zz", "https://example.org/%25zz"),
        ("https://example.org/%7b%7D", "https://example.org/%7b%7D"),
        (
            "https://example.org/α?q=日本",
            "https://example.org/α?q=日本",
        ),
    ];
    for (raw, stored) in rows {
        let (rid, _) = add(&s, &lovelace, raw).unwrap();
        assert_eq!(
            item(&s, &lovelace).resource(&rid).unwrap().url,
            stored,
            "{raw:?}"
        );
        // What is stored goes through the op again unchanged.
        let (rid, _) = add(&s, &lovelace, stored).unwrap();
        assert_eq!(
            item(&s, &lovelace).resource(&rid).unwrap().url,
            stored,
            "{stored:?}"
        );
    }
}

#[test]
fn an_address_that_was_valid_is_stored_byte_for_byte() {
    let valid = [
        "http://localhost",
        "HTTPS://example.org:44/a%20b?q=α#section",
        "http://[::1]:8080/",
    ];
    let mut from_fixtures = Vec::new();
    for name in ["store-basic", "store-v12"] {
        let (_dir, s) = fixture(name);
        for (path, _) in s.list().unwrap() {
            if path.as_str().starts_with("items/") && path.as_str().ends_with(".md") {
                let (bytes, _) = s.read(&path).unwrap().unwrap();
                let item = Item::parse(&bytes).unwrap();
                from_fixtures.extend(item.resources.into_iter().map(|r| r.url));
            }
        }
    }
    assert!(from_fixtures.len() >= 4, "{from_fixtures:?}");
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    for url in valid.iter().map(|u| u.to_string()).chain(from_fixtures) {
        let (rid, _) = add(&s, &lovelace, &url).unwrap();
        assert_eq!(item(&s, &lovelace).resource(&rid).unwrap().url, url);
        // `edit_resource` too: the same address is no change at all.
        let before = files(s.dir());
        let result = ops::edit_resource(
            &s,
            &lovelace,
            &rid,
            patch(Some(&url), None),
            seen(&s, &lovelace),
            ACTOR,
        )
        .unwrap();
        assert!(result.is_none(), "{url}");
        assert_eq!(files(s.dir()), before);
    }
}

#[test]
fn add_resource_refuses_what_the_rewrite_cannot_repair_and_writes_nothing() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let count = item(&s, &lovelace).resources.len();
    for url in [
        "",
        "example.org/a b",
        "ftp://example.org/a b",
        "https://exa mple.org/a b",
        "https://:80/a b",
    ] {
        let before = files(s.dir());
        let error = add(&s, &lovelace, url).unwrap_err();
        assert_eq!(
            invalid_keys(error),
            [format!("resources[{count}].url")],
            "{url:?}"
        );
        assert_eq!(files(s.dir()), before, "{url:?}");
    }
}

#[test]
fn add_resource_with_a_stale_hash_is_stale_and_writes_nothing() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let seen_hash = seen(&s, &lovelace);
    ops::set_resource_note(
        &s,
        &lovelace,
        PLAIN,
        Some("meanwhile".into()),
        seen_hash,
        ACTOR,
    )
    .unwrap();
    let before = files(s.dir());
    let error = ops::add_resource(
        &s,
        &lovelace,
        ops::NewResource {
            url: long_raw(),
            ..Default::default()
        },
        seen_hash,
        ACTOR,
    )
    .unwrap_err();
    assert!(error.is_stale(), "{error}");
    assert_eq!(files(s.dir()), before);
}

#[test]
fn edit_resource_stores_a_pasted_address_encoded_and_drops_the_archive() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let raw = long_raw();
    let blob: Hash = BLOB.parse().unwrap();
    let before = files(s.dir());
    let head = s.plan_head().unwrap();

    let change = ops::edit_resource(
        &s,
        &lovelace,
        ARCHIVED,
        patch(Some(&format!("\t{raw} \n")), None),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap()
    .expect("a change");

    let after = files(s.dir());
    assert_eq!(changed(&before, &after), [format!("items/{LOVELACE}.md")]);
    assert_eq!(s.changes_since(head, 10).unwrap().changes, [change]);
    let r = item(&s, &lovelace).resource(ARCHIVED).unwrap().clone();
    assert_eq!(r.url, long_stored(&raw));
    assert_eq!((r.archive, r.archived_at), (None, None));
    assert!(s.has_blob(&blob));
    let now = item(&s, &lovelace);
    assert!(now.validate().is_empty());
    assert_eq!(
        now.resource(PLAIN),
        item_before(&before, &lovelace).resource(PLAIN)
    );
}

fn item_before(before: &Files, id: &ItemId) -> Item {
    Item::parse(&before[Path::new("items").join(format!("{id}.md")).as_path()]).unwrap()
}

#[test]
fn an_address_that_equals_the_stored_one_after_the_rewrite_changes_nothing() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let raw = long_raw();
    // Store the long address on the archived link first, then archive it again.
    ops::edit_resource(
        &s,
        &lovelace,
        ARCHIVED,
        patch(Some(&raw), None),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap()
    .expect("a change");
    let blob: Hash = BLOB.parse().unwrap();
    ops::set_archive(
        &s,
        &lovelace,
        ARCHIVED,
        &blob,
        None,
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap();
    let before = files(s.dir());
    let head = s.plan_head().unwrap();
    let old = item(&s, &lovelace);
    assert_eq!(old.resource(ARCHIVED).unwrap().archive, Some(blob));

    let same = [
        raw.clone(),
        long_stored(&raw),
        format!("  {raw}\n"),
        format!("\t{}\r\n", long_stored(&raw)),
        raw.replacen("workflows", "work\nflows", 1),
    ];
    for url in &same {
        for expect in [seen(&s, &lovelace), Expect::Any] {
            let result = ops::edit_resource(
                &s,
                &lovelace,
                ARCHIVED,
                patch(Some(url), Some(Some("sacctmgr manual"))),
                expect,
                ACTOR,
            )
            .unwrap();
            assert!(result.is_none(), "{url:?}");
        }
    }
    assert_eq!(
        files(s.dir()),
        before,
        "no byte of the store, the journal included"
    );
    assert_eq!(s.plan_head().unwrap(), head);
    assert_eq!(item(&s, &lovelace), old);
    assert_eq!(
        item(&s, &lovelace).resource(ARCHIVED).unwrap().archive,
        Some(blob),
        "the copy is kept"
    );
}

#[test]
fn an_address_that_differs_after_the_rewrite_drops_the_archive_as_before() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    ops::edit_resource(
        &s,
        &lovelace,
        ARCHIVED,
        patch(Some("https://example.org/a b"), None),
        seen(&s, &lovelace),
        ACTOR,
    )
    .unwrap()
    .expect("a change");
    assert_eq!(
        item(&s, &lovelace).resource(ARCHIVED).unwrap().url,
        "https://example.org/a%20b"
    );
    assert_eq!(
        item(&s, &lovelace).resource(ARCHIVED).unwrap().archive,
        None
    );
}

#[test]
fn edit_resource_refuses_what_the_rewrite_cannot_repair_with_a_stale_hash_first() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id(LOVELACE);
    let seen_hash = seen(&s, &lovelace);
    ops::set_resource_note(
        &s,
        &lovelace,
        PLAIN,
        Some("meanwhile".into()),
        seen_hash,
        ACTOR,
    )
    .unwrap();
    let before = files(s.dir());
    for url in [long_raw(), "https://exa mple.org/".into()] {
        let error = ops::edit_resource(
            &s,
            &lovelace,
            ARCHIVED,
            patch(Some(&url), None),
            seen_hash,
            ACTOR,
        )
        .unwrap_err();
        assert!(error.is_stale(), "{error}");
    }
    assert_eq!(files(s.dir()), before);
    let error = refused(
        &s,
        &lovelace,
        ARCHIVED,
        patch(Some("https://exa mple.org/a b"), None),
    );
    assert_eq!(invalid_keys(error), ["resources[0].url"]);
}

// R151-6: a stored address that is readable but not in the rule's form (it can arrive by sync or
// a hand edit) keeps its archived copy when an edit does not change the address in meaning.
fn with_stored_address(address: &str) -> (TempDir, Store) {
    let (dir, s) = fixture("store-basic");
    let file = dir.path().join(format!("items/{LOVELACE}.md"));
    let text = fs::read_to_string(&file).unwrap();
    let old = "url = \"https://slurm.schedmd.com/sacctmgr.html\"";
    assert!(text.contains(old));
    fs::write(&file, text.replace(old, &format!("url = \"{address}\""))).unwrap();
    drop(s);
    let s = Store::open(dir.path()).unwrap();
    (dir, s)
}

#[test]
fn an_edit_that_changes_no_address_in_meaning_rewrites_it_and_keeps_the_archive() {
    const SPACED: &str = "https://slurm.schedmd.com/a b.html";
    const RULE: &str = "https://slurm.schedmd.com/a%20b.html";
    let lovelace = id(LOVELACE);
    let path = format!("items/{LOVELACE}.md");
    let archived = |s: &Store| {
        ops::load_item(s, &lovelace)
            .unwrap()
            .0
            .resource(ARCHIVED)
            .unwrap()
            .clone()
    };

    // The form of the Edit pop-over posts the stored text with the new title.
    let (_dir, s) = with_stored_address(SPACED);
    let held = archived(&s);
    assert_eq!(held.url, SPACED);
    let before = files(s.dir());
    let expect = seen(&s, &lovelace);
    let p = patch(Some(SPACED), Some(Some("renamed")));
    let change = ops::edit_resource(&s, &lovelace, ARCHIVED, p, expect, ACTOR).unwrap();
    assert!(change.is_some());
    assert_eq!(changed(&before, &files(s.dir())), [path.as_str()]);
    let now = archived(&s);
    assert_eq!(now.url, RULE);
    assert_eq!(now.title.as_deref(), Some("renamed"));
    assert_eq!(
        (&now.archive, &now.archived_at),
        (&held.archive, &held.archived_at)
    );
    assert!(now.archive.is_some());

    // The address alone, typed in the rule's form: written, copy kept.
    let (_dir, s) = with_stored_address(SPACED);
    let before = files(s.dir());
    let expect = seen(&s, &lovelace);
    let p = patch(Some(RULE), None);
    assert!(
        ops::edit_resource(&s, &lovelace, ARCHIVED, p, expect, ACTOR)
            .unwrap()
            .is_some()
    );
    assert_eq!(changed(&before, &files(s.dir())), [path.as_str()]);
    let now = archived(&s);
    assert_eq!((now.url.as_str(), now.archive.is_some()), (RULE, true));

    // Another address in meaning drops the copy, as before; the blob stays.
    let (_dir, s) = with_stored_address(SPACED);
    let before = files(s.dir());
    let expect = seen(&s, &lovelace);
    let p = patch(Some("https://slurm.schedmd.com/other.html"), None);
    assert!(
        ops::edit_resource(&s, &lovelace, ARCHIVED, p, expect, ACTOR)
            .unwrap()
            .is_some()
    );
    let now = archived(&s);
    assert_eq!(now.url, "https://slurm.schedmd.com/other.html");
    assert_eq!((now.archive, now.archived_at), (None, None));
    assert_eq!(
        changed(&before, &files(s.dir())),
        [path.as_str()],
        "the blob stays"
    );

    // A save that sends no address still refuses the item while it holds an address that
    // the writer refuses, as before.
    let (_dir, s) = with_stored_address(SPACED);
    let before = files(s.dir());
    let expect = seen(&s, &lovelace);
    let p = patch(None, Some(Some("renamed")));
    assert!(ops::edit_resource(&s, &lovelace, ARCHIVED, p, expect, ACTOR).is_err());
    assert_eq!(files(s.dir()), before);
}
