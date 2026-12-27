//! The three ops of repositories: `add_repository`, `edit_repository` and `pin_repository`, and
//! the refusals of `set_archive` and `edit_resource` (`docs/DESIGN.md` §5.4 "Repositories (M12)",
//! §11 case "The three ops").

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use noted_core::item::ResourceKind;
use noted_core::ops::{
    self, ItemPatch, NewRepository, OpError, PinChange, RepositoryPatch, ResourcePatch,
};
use noted_core::repository::{RepoInput, check_address, check_pin, check_ref};
use noted_core::{Change, DocPath, Expect, Hash, Item, ItemId, Resource, Store, StoreError};
use tempfile::TempDir;

const ACTOR: &str = "repo-test";
// A note without events, a todo with an event log and one link (`LINK`), in `store-v12`.
const NOTE: &str = "01M8RQKRF80000000000000001";
const TODO: &str = "01M8RQKSEG0000000000000002";
const LINK: &str = "ref001";
const ADDRESS: &str = "git@example.org:team/noted_rs.git";
const OTHER: &str = "https://example.org/team/other.git";
const PIN1: &str = "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4";
const PIN2: &str = "0123456789abcdef0123456789abcdef01234567";
const HOSTILE_ID: &str = "01JF3Z8K4T9XQ2M7N5P6R8S0VW";
const HOSTILE: [&str; 3] = [
    "git = \"file:///etc/passwd\"\n",
    "git_ref = \"--upload-pack=x\"\n",
    "git_pin = \"NOT HEX\"\n",
];

type Files = BTreeMap<PathBuf, Vec<u8>>;

// Every file of the store, the journal and the device state included.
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

fn v12() -> (TempDir, Store) {
    fixture("store-v12")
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

fn text(s: &Store, path: &DocPath) -> String {
    String::from_utf8(s.read(path).unwrap().unwrap().0).unwrap()
}

fn schema(s: &Store) -> u32 {
    s.config().unwrap().schema
}

// What happened to a store since `probe`: the synced files whose bytes differ, appear or vanish
// (the device state is not listed), and the paths of the journal's new entries.
struct Probe {
    before: Files,
    head: u64,
}

fn probe(s: &Store) -> Probe {
    Probe {
        before: files(s.dir()),
        head: s.plan_head().unwrap(),
    }
}

impl Probe {
    fn changed(&self, s: &Store) -> Vec<String> {
        let after = files(s.dir());
        self.before
            .keys()
            .chain(after.keys())
            .filter(|p| !p.starts_with(".noted") && self.before.get(*p) != after.get(*p))
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    fn journal(&self, s: &Store) -> Vec<String> {
        let page = s.changes_since(self.head, 100).unwrap();
        assert!(!page.more);
        page.changes
            .iter()
            .map(|c| c.path.as_str().to_owned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    // The files and the journal agree: exactly these paths were written.
    fn assert_wrote(&self, s: &Store, paths: &[&DocPath]) {
        let mut want: Vec<String> = paths.iter().map(|p| p.as_str().to_owned()).collect();
        want.sort();
        assert_eq!(self.changed(s), want, "files written");
        assert_eq!(self.journal(s), want, "journal entries");
    }

    fn assert_untouched(&self, s: &Store) {
        assert_eq!(self.changed(s), Vec::<String>::new(), "no byte changed");
        assert_eq!(s.plan_head().unwrap(), self.head, "no journal entry");
    }
}

fn input(text: &str) -> RepoInput {
    RepoInput::parse(text).unwrap()
}

fn new_repository(text: &str) -> NewRepository {
    NewRepository {
        input: input(text),
        title: None,
        note: None,
    }
}

fn add(s: &Store, item: &ItemId, text: &str) -> String {
    ops::add_repository(s, item, new_repository(text), seen(s, item), ACTOR)
        .unwrap()
        .0
}

fn resource(s: &Store, item_id: &ItemId, rid: &str) -> Resource {
    item(s, item_id).resource(rid).unwrap().clone()
}

fn pin_to(
    s: &Store,
    item: &ItemId,
    rid: &str,
    address: &str,
    git_ref: Option<&str>,
    pin: Option<&str>,
) -> Result<Option<Change>, OpError> {
    let change = PinChange {
        address: address.to_owned(),
        git_ref: git_ref.map(str::to_owned),
        pin: pin.map(str::to_owned),
    };
    ops::pin_repository(s, item, rid, change, seen(s, item), ACTOR)
}

fn edit(
    s: &Store,
    item: &ItemId,
    rid: &str,
    patch: RepositoryPatch,
) -> Result<Option<Change>, OpError> {
    ops::edit_repository(s, item, rid, patch, seen(s, item), ACTOR)
}

fn title_patch(title: &str) -> RepositoryPatch {
    RepositoryPatch {
        title: Some(Some(title.into())),
        ..Default::default()
    }
}

fn problems(error: OpError) -> Vec<(String, String)> {
    match error {
        OpError::Invalid(problems) => problems.into_iter().map(|p| (p.key, p.message)).collect(),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

fn invalid(error: OpError, key: &str, message: &str) {
    assert_eq!(problems(error), [(key.to_owned(), message.to_owned())]);
}

fn with_schema(text: &str, from: u32, to: u32) -> String {
    let from = format!("schema = {from}");
    assert!(text.contains(&from), "{text}");
    text.replace(&from, &format!("schema = {to}"))
}

// An item with one repository, written by hand, for what no op makes: a stored part that fails
// its check, and a store at schema 2 that holds a repository.
fn repository_item(keys: &str) -> String {
    format!(
        "+++\nid = \"{HOSTILE_ID}\"\nkind = \"note\"\ntitle = \"Where the design lives\"\nposition = \"k\"\ncreated = \"2026-12-14T09:30:00Z\"\nupdated = \"2026-12-14T09:40:00Z\"\n\n[[resources]]\nid = \"r4m7qa\"\n{keys}+++\n\nA note.\n"
    )
}

fn place(s: &Store, text: &str) -> ItemId {
    let item_id = id(HOSTILE_ID);
    fs::write(s.dir().join(DocPath::item(&item_id).as_str()), text).unwrap();
    item_id
}

fn hostile_text() -> String {
    repository_item(&format!("{}title = \"odd\"\n", HOSTILE.concat()))
}

// ----- add_repository -----

#[test]
fn add_repository_writes_the_item_and_raises_a_schema_2_store_in_the_same_batch() {
    let (_dir, s) = v12();
    let note = id(NOTE);
    assert_eq!(schema(&s), 2);
    let marker_before = text(&s, &DocPath::config());
    let p = probe(&s);

    let (rid, change) = ops::add_repository(
        &s,
        &note,
        new_repository("git@example.org:team/noted_rs.git#main"),
        seen(&s, &note),
        ACTOR,
    )
    .unwrap();

    p.assert_wrote(&s, &[&DocPath::item(&note), &DocPath::config()]);
    assert_eq!(change.path, DocPath::item(&note));
    assert_eq!(change.actor, ACTOR);
    assert_eq!(schema(&s), 3);
    assert_eq!(
        text(&s, &DocPath::config()),
        with_schema(&marker_before, 2, 3),
        "only the number changes"
    );
    // The two docs are one batch: the marker's journal entry follows the item's at once.
    let page = s.changes_since(p.head, 10).unwrap();
    assert_eq!(page.changes.len(), 2);
    assert_eq!(page.changes[0].seq + 1, page.changes[1].seq);
    assert!(s.inconsistent_levels().unwrap().is_empty());

    let r = resource(&s, &note, &rid);
    assert_eq!(r.kind(), ResourceKind::Repository);
    assert_eq!(r.git.as_deref(), Some(ADDRESS));
    assert_eq!(r.git_ref.as_deref(), Some("main"));
    assert_eq!(r.git_pin, None, "no pin");
    assert_eq!(r.url, "");
    assert!(r.file.is_none() && r.archive.is_none() && r.archived_at.is_none());
    let stored = item(&s, &note);
    assert_eq!(stored.validate(), []);
    assert!(stored.needs_schema_3());
    assert_eq!(
        stored.to_bytes(),
        fs::read(s.dir().join(DocPath::item(&note).as_str())).unwrap(),
        "the file is in its canonical form"
    );
}

#[test]
fn add_repository_on_a_schema_3_store_writes_the_item_alone() {
    let (_dir, s) = v12();
    let note = id(NOTE);
    add(&s, &note, ADDRESS);
    assert_eq!(schema(&s), 3);
    let marker = text(&s, &DocPath::config());
    let p = probe(&s);

    add(&s, &note, OTHER);

    p.assert_wrote(&s, &[&DocPath::item(&note)]);
    assert_eq!(text(&s, &DocPath::config()), marker);
    assert_eq!(item(&s, &note).resources.len(), 2);
}

#[test]
fn add_repository_raises_a_schema_1_store_to_3() {
    let (_dir, s) = fixture("store-basic");
    let lovelace = id("01M9SY6DNVZS8JAG15ZS5YMNRZ");
    assert_eq!(schema(&s), 1);
    let marker = text(&s, &DocPath::config());
    let p = probe(&s);

    add(&s, &lovelace, ADDRESS);

    p.assert_wrote(&s, &[&DocPath::item(&lovelace), &DocPath::config()]);
    assert_eq!(text(&s, &DocPath::config()), with_schema(&marker, 1, 3));
    assert!(s.inconsistent_levels().unwrap().is_empty());
}

#[test]
fn add_repository_with_expect_any_to_a_todo_appends_no_event_of_its_own() {
    // The shared write path may append the `state` event of a todo whose stored state is stale
    // (as `add_resource` does); this todo's is not, and the op adds none of its own.
    let (_dir, s) = v12();
    let todo = id(TODO);
    let log = DocPath::events(&todo);
    let log_before = s.read(&log).unwrap().unwrap().0;
    let p = probe(&s);

    ops::add_repository(&s, &todo, new_repository(ADDRESS), Expect::Any, ACTOR).unwrap();

    p.assert_wrote(&s, &[&DocPath::item(&todo), &DocPath::config()]);
    assert_eq!(s.read(&log).unwrap().unwrap().0, log_before, "no event");
    // The link that was there stays as it was.
    assert_eq!(
        resource(&s, &todo, LINK).url,
        "https://example.invalid/onboarding"
    );
}

#[test]
fn add_repository_trims_every_text_and_stores_the_address_as_typed() {
    let (_dir, s) = v12();
    let note = id(NOTE);

    let new = NewRepository {
        input: RepoInput {
            address: "  OWNER/REPO.git \n".into(),
            git_ref: Some(" release/1 ".into()),
        },
        title: Some("  noted source  ".into()),
        note: Some("\n  the design is in docs/\n".into()),
    };
    let (rid, _) = ops::add_repository(&s, &note, new, seen(&s, &note), ACTOR).unwrap();
    let r = resource(&s, &note, &rid);
    assert_eq!(r.git.as_deref(), Some("OWNER/REPO.git"), "not expanded");
    assert_eq!(r.git_ref.as_deref(), Some("release/1"));
    assert_eq!(r.title.as_deref(), Some("noted source"));
    assert_eq!(r.note.as_deref(), Some("the design is in docs/"));

    let blank = NewRepository {
        input: RepoInput {
            address: ADDRESS.into(),
            git_ref: Some("  ".into()),
        },
        title: Some(" \t ".into()),
        note: Some("\n".into()),
    };
    let (rid, _) = ops::add_repository(&s, &note, blank, seen(&s, &note), ACTOR).unwrap();
    let r = resource(&s, &note, &rid);
    assert_eq!(
        (r.git_ref, r.title, r.note),
        (None, None, None),
        "blank is absent"
    );
}

#[test]
fn two_equal_repositories_are_two_resources() {
    let (_dir, s) = v12();
    let note = id(NOTE);
    let first = add(&s, &note, "git@example.org:team/noted_rs.git#main");
    let second = add(&s, &note, "git@example.org:team/noted_rs.git#main");
    assert_ne!(first, second);
    let stored = item(&s, &note);
    assert_eq!(stored.resources.len(), 2);
    assert_eq!(stored.resources[0].git, stored.resources[1].git);
    assert_eq!(stored.validate(), []);
}

#[test]
fn a_bad_address_branch_or_title_is_invalid_with_its_key_and_writes_nothing() {
    let (_dir, s) = v12();
    let todo = id(TODO);
    assert_eq!(item(&s, &todo).resources.len(), 1);
    let p = probe(&s);
    let try_add = |input: RepoInput, title: Option<&str>| {
        let new = NewRepository {
            input,
            title: title.map(str::to_owned),
            note: None,
        };
        ops::add_repository(&s, &todo, new, seen(&s, &todo), ACTOR).unwrap_err()
    };
    let at = |address: &str, git_ref: Option<&str>| RepoInput {
        address: address.into(),
        git_ref: git_ref.map(str::to_owned),
    };

    // The new resource would be the second: `resources[1]`.
    for bad in [
        "file:///etc/passwd",
        "ext::sh -c id",
        "-oProxyCommand=x",
        "git://example.org/x.git",
        "",
        "   ",
        "https://user:pw@example.org/x.git",
    ] {
        let sentence = check_address(bad.trim()).unwrap_err().to_string();
        invalid(try_add(at(bad, None), None), "resources[1].git", &sentence);
    }
    invalid(
        try_add(at(ADDRESS, Some("-x")), None),
        "resources[1].git_ref",
        "a branch or tag name cannot start with -, which git would read as an option; write the name",
    );
    for bad in ["refs/heads/main", "a..b", "HEAD", PIN1, "x y", "a.lock"] {
        let sentence = check_ref(bad).unwrap_err().to_string();
        invalid(
            try_add(at(ADDRESS, Some(bad)), None),
            "resources[1].git_ref",
            &sentence,
        );
    }
    invalid(
        try_add(at(ADDRESS, None), Some("two\nlines")),
        "resources[1].title",
        "expected one line",
    );
    let long = "t".repeat(noted_core::limits::MAX_TITLE_CHARS + 1);
    invalid(
        try_add(at(ADDRESS, None), Some(&long)),
        "resources[1].title",
        &format!(
            "expected at most {} characters",
            noted_core::limits::MAX_TITLE_CHARS
        ),
    );
    // A pin cannot be typed: `#` starts the branch, and a commit id is not a branch.
    assert!(RepoInput::parse(&format!("{ADDRESS}#{PIN1}")).is_err());

    p.assert_untouched(&s);
    assert_eq!(schema(&s), 2, "a refusal raises nothing");
}

// ----- stale versions -----

#[test]
fn a_stale_expect_writes_nothing_in_every_op() {
    let (_dir, s) = v12();
    let note = id(NOTE);
    let rid = add(&s, &note, "git@example.org:team/noted_rs.git#main");
    let stale = seen(&s, &note);
    // Someone else writes the item after the author read it.
    ops::update_item(
        &s,
        &note,
        ItemPatch {
            title: Some("Operations, edited".into()),
            ..Default::default()
        },
        stale,
        ACTOR,
    )
    .unwrap();
    let p = probe(&s);

    let error = ops::add_repository(&s, &note, new_repository(OTHER), stale, ACTOR).unwrap_err();
    assert!(error.is_stale(), "{error:?}");
    assert!(matches!(error, OpError::Store(StoreError::Stale { .. })));
    let patch = RepositoryPatch {
        address: Some(OTHER.into()),
        ..Default::default()
    };
    let error = ops::edit_repository(&s, &note, &rid, patch, stale, ACTOR).unwrap_err();
    assert!(error.is_stale(), "{error:?}");
    // Not even an unchanged patch is answered `Ok(None)` for a version that is not current.
    let error = ops::edit_repository(&s, &note, &rid, RepositoryPatch::default(), stale, ACTOR)
        .unwrap_err();
    assert!(error.is_stale(), "{error:?}");
    let change = PinChange {
        address: ADDRESS.into(),
        git_ref: Some("main".into()),
        pin: Some(PIN1.into()),
    };
    let error = ops::pin_repository(&s, &note, &rid, change, stale, ACTOR).unwrap_err();
    assert!(error.is_stale(), "{error:?}");

    p.assert_untouched(&s);
    assert_eq!(resource(&s, &note, &rid).git_pin, None);
}

// ----- edit_repository -----

#[test]
fn edit_repository_changes_the_four_parts_in_one_write_of_the_item() {
    let (_dir, s) = v12();
    let note = id(NOTE);
    let rid = add(&s, &note, "git@example.org:team/noted_rs.git#main");
    let other = add(&s, &note, OTHER);
    let old_other = resource(&s, &note, &other);
    let p = probe(&s);

    let patch = RepositoryPatch {
        address: Some(format!(" {OTHER} ")),
        git_ref: Some(Some(" next ".into())),
        title: Some(Some(" Mirror ".into())),
        note: Some(Some("\nthe copy\n".into())),
    };
    let change = edit(&s, &note, &rid, patch).unwrap().unwrap();

    p.assert_wrote(&s, &[&DocPath::item(&note)]);
    assert_eq!(change.path, DocPath::item(&note));
    let r = resource(&s, &note, &rid);
    assert_eq!(r.git.as_deref(), Some(OTHER));
    assert_eq!(r.git_ref.as_deref(), Some("next"));
    assert_eq!(r.title.as_deref(), Some("Mirror"));
    assert_eq!(r.note.as_deref(), Some("the copy"));
    assert_eq!(resource(&s, &note, &other), old_other, "the others stay");
    assert_eq!(item(&s, &note).validate(), []);
    assert_eq!(schema(&s), 3);

    // The title and the note can be removed; the branch can go back to the default.
    let patch = RepositoryPatch {
        git_ref: Some(None),
        title: Some(None),
        note: Some(Some("  ".into())),
        ..Default::default()
    };
    edit(&s, &note, &rid, patch).unwrap().unwrap();
    let r = resource(&s, &note, &rid);
    assert_eq!((r.git_ref, r.title, r.note), (None, None, None));
    assert_eq!(r.git.as_deref(), Some(OTHER));
}

#[test]
fn edit_repository_drops_the_pin_when_the_address_or_the_branch_changes_and_keeps_it_otherwise() {
    let (_dir, s) = v12();
    let note = id(NOTE);
    let rid = add(&s, &note, "git@example.org:team/noted_rs.git#main");
    let pinned = |s: &Store| {
        pin_to(s, &note, &rid, ADDRESS, Some("main"), Some(PIN1))
            .unwrap()
            .unwrap();
        assert_eq!(resource(s, &note, &rid).git_pin.as_deref(), Some(PIN1));
    };

    // Kept: a new title, a new note, both, and an address that is the stored one.
    pinned(&s);
    edit(&s, &note, &rid, title_patch("noted source"))
        .unwrap()
        .unwrap();
    let patch = RepositoryPatch {
        note: Some(Some("a note".into())),
        ..Default::default()
    };
    edit(&s, &note, &rid, patch).unwrap().unwrap();
    let patch = RepositoryPatch {
        address: Some(ADDRESS.into()),
        git_ref: Some(Some("main".into())),
        title: Some(Some("renamed".into())),
        note: None,
    };
    edit(&s, &note, &rid, patch).unwrap().unwrap();
    assert_eq!(resource(&s, &note, &rid).git_pin.as_deref(), Some(PIN1));

    // Dropped, in the same write: a new address, a new branch, the default branch.
    for patch in [
        RepositoryPatch {
            address: Some(OTHER.into()),
            ..Default::default()
        },
        RepositoryPatch {
            git_ref: Some(Some("next".into())),
            ..Default::default()
        },
        RepositoryPatch {
            git_ref: Some(None),
            ..Default::default()
        },
        RepositoryPatch {
            address: Some(OTHER.into()),
            git_ref: Some(Some("next".into())),
            title: Some(Some("both".into())),
            note: None,
        },
    ] {
        let (address, git_ref, stored_pin) = {
            let r = resource(&s, &note, &rid);
            (r.git.unwrap(), r.git_ref, r.git_pin)
        };
        // Pin what is stored now (to a commit that it does not have yet), then edit.
        let commit = if stored_pin.as_deref() == Some(PIN1) {
            PIN2
        } else {
            PIN1
        };
        pin_to(&s, &note, &rid, &address, git_ref.as_deref(), Some(commit))
            .unwrap()
            .unwrap();
        let p = probe(&s);
        let before = item(&s, &note);
        edit(&s, &note, &rid, patch).unwrap().unwrap();
        p.assert_wrote(&s, &[&DocPath::item(&note)]);
        let after = resource(&s, &note, &rid);
        assert_eq!(after.git_pin, None, "dropped in the write that moved it");
        assert_ne!(
            (&after.git, &after.git_ref),
            (&before.resources[0].git, &before.resources[0].git_ref)
        );
        // A change of the branch to the one it has, or of the address to the one it has, is none.
        let same = RepositoryPatch {
            address: after.git.clone(),
            git_ref: Some(after.git_ref.clone()),
            ..Default::default()
        };
        assert!(edit(&s, &note, &rid, same).unwrap().is_none());
    }
}

#[test]
fn an_unchanged_patch_is_ok_none_and_writes_nothing() {
    let (_dir, s) = v12();
    let note = id(NOTE);
    let new = NewRepository {
        input: input("git@example.org:team/noted_rs.git#main"),
        title: Some("noted source".into()),
        note: Some("the note".into()),
    };
    let (rid, _) = ops::add_repository(&s, &note, new, seen(&s, &note), ACTOR).unwrap();
    let p = probe(&s);

    let patches = [
        RepositoryPatch::default(),
        RepositoryPatch {
            address: Some(ADDRESS.into()),
            git_ref: Some(Some("main".into())),
            title: Some(Some("noted source".into())),
            note: Some(Some("the note".into())),
        },
        // What a form sends back: the typed text with white space at the ends.
        RepositoryPatch {
            address: Some(format!("{ADDRESS}\n")),
            git_ref: Some(Some(" main".into())),
            title: Some(Some(" noted source ".into())),
            note: Some(Some("the note\n".into())),
        },
    ];
    for patch in patches {
        assert!(edit(&s, &note, &rid, patch).unwrap().is_none());
    }
    // Also with `Expect::Any`.
    let any = ops::edit_repository(
        &s,
        &note,
        &rid,
        RepositoryPatch::default(),
        Expect::Any,
        ACTOR,
    );
    assert!(any.unwrap().is_none());
    p.assert_untouched(&s);
}

#[test]
fn edit_repository_refuses_what_is_not_a_repository_and_a_bad_new_part() {
    let (_dir, s) = v12();
    let todo = id(TODO);
    let rid = add(&s, &todo, "git@example.org:team/noted_rs.git#main");
    pin_to(&s, &todo, &rid, ADDRESS, Some("main"), Some(PIN1))
        .unwrap()
        .unwrap();
    // A file resource, made by the op that makes them.
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("notes.txt");
    fs::write(&path, b"text").unwrap();
    let stored = ops::import_file(&s, &path).unwrap();
    let (file, _) = ops::attach_file(&s, &todo, &stored, None, seen(&s, &todo), ACTOR).unwrap();
    let p = probe(&s);
    let n = |s: &Store, rid: &str| {
        item(s, &todo)
            .resources
            .iter()
            .position(|r| r.id == rid)
            .unwrap()
    };

    let error = edit(&s, &todo, LINK, title_patch("x")).unwrap_err();
    invalid(error, "resources[0].git", "a link is not a repository");
    let error = edit(&s, &todo, &file, title_patch("x")).unwrap_err();
    invalid(
        error,
        &format!("resources[{}].git", n(&s, &file)),
        "a file is not a repository",
    );
    let error = edit(&s, &todo, "nope00", title_patch("x")).unwrap_err();
    assert!(
        matches!(&error, OpError::UnknownResource { resource, .. } if resource == "nope00"),
        "{error:?}"
    );

    let key = format!("resources[{}]", n(&s, &rid));
    for bad in [
        "file:///etc",
        "ext::sh",
        "-x",
        "",
        "git://example.org/x.git",
    ] {
        let patch = RepositoryPatch {
            address: Some(bad.into()),
            ..Default::default()
        };
        let sentence = check_address(bad).unwrap_err().to_string();
        invalid(
            edit(&s, &todo, &rid, patch).unwrap_err(),
            &format!("{key}.git"),
            &sentence,
        );
    }
    for bad in ["-x", "refs/heads/x", "a..b", PIN1] {
        let patch = RepositoryPatch {
            git_ref: Some(Some(bad.into())),
            ..Default::default()
        };
        let sentence = check_ref(bad).unwrap_err().to_string();
        invalid(
            edit(&s, &todo, &rid, patch).unwrap_err(),
            &format!("{key}.git_ref"),
            &sentence,
        );
    }
    invalid(
        edit(&s, &todo, &rid, title_patch("a\nb")).unwrap_err(),
        &format!("{key}.title"),
        "expected one line",
    );
    // A refusal drops no pin and writes nothing: a good title beside a bad address is not saved.
    let patch = RepositoryPatch {
        address: Some("file:///etc".into()),
        title: Some(Some("saved?".into())),
        ..Default::default()
    };
    assert!(matches!(
        edit(&s, &todo, &rid, patch),
        Err(OpError::Invalid(_))
    ));
    p.assert_untouched(&s);
    assert_eq!(resource(&s, &todo, &rid).git_pin.as_deref(), Some(PIN1));
}

#[test]
fn a_stored_address_that_fails_its_check_is_read_shown_and_written_back_byte_for_byte() {
    let (_dir, s) = v12();
    let start = hostile_text();
    let parsed = Item::parse(start.as_bytes()).unwrap();
    assert_eq!(
        parsed.validate(),
        [],
        "the item is valid: validate checks no part"
    );
    assert_eq!(parsed.to_bytes(), start.as_bytes());
    assert!(check_address("file:///etc/passwd").is_err());
    assert!(check_ref("--upload-pack=x").is_err());
    assert!(check_pin("NOT HEX").is_err());
    let hostile = place(&s, &start);
    let keys = HOSTILE.concat();
    let kept = |s: &Store| {
        let now = text(s, &DocPath::item(&hostile));
        assert!(
            now.contains(&keys),
            "the three keys stay as they were:\n{now}"
        );
        let r = resource(s, &hostile, "r4m7qa");
        assert_eq!(r.git.as_deref(), Some("file:///etc/passwd"));
        assert_eq!(r.git_ref.as_deref(), Some("--upload-pack=x"));
        assert_eq!(r.git_pin.as_deref(), Some("NOT HEX"));
    };
    let doc = DocPath::item(&hostile);

    // The title of the resource, by a patch that names only it, and by the form's whole patch.
    let p = probe(&s);
    edit(&s, &hostile, "r4m7qa", title_patch("edited"))
        .unwrap()
        .unwrap();
    // The first write of a store at schema 2 that holds a repository raises it.
    p.assert_wrote(&s, &[&doc, &DocPath::config()]);
    assert_eq!(schema(&s), 3);
    kept(&s);
    assert_eq!(
        resource(&s, &hostile, "r4m7qa").title.as_deref(),
        Some("edited")
    );
    let whole = RepositoryPatch {
        address: Some("file:///etc/passwd".into()),
        git_ref: Some(Some("--upload-pack=x".into())),
        title: Some(Some("edited again".into())),
        note: Some(Some("a note".into())),
    };
    edit(&s, &hostile, "r4m7qa", whole).unwrap().unwrap();
    kept(&s);
    assert_eq!(
        resource(&s, &hostile, "r4m7qa").note.as_deref(),
        Some("a note")
    );

    // The note of the resource, the title and the body of the item.
    ops::set_resource_note(&s, &hostile, "r4m7qa", None, seen(&s, &hostile), ACTOR).unwrap();
    kept(&s);
    let patch = ItemPatch {
        title: Some("A new title".into()),
        body: Some("A new body\n".into()),
        ..Default::default()
    };
    ops::update_item(&s, &hostile, patch, seen(&s, &hostile), ACTOR).unwrap();
    kept(&s);
    let (stored, _) = ops::load_item(&s, &hostile).unwrap();
    assert_eq!(stored.title, "A new title");
    assert_eq!(stored.validate(), []);

    // The part is repaired by editing that part: a good address replaces it and drops the pin.
    let patch = RepositoryPatch {
        address: Some(ADDRESS.into()),
        ..Default::default()
    };
    edit(&s, &hostile, "r4m7qa", patch).unwrap().unwrap();
    let r = resource(&s, &hostile, "r4m7qa");
    assert_eq!(r.git.as_deref(), Some(ADDRESS));
    assert_eq!(r.git_pin, None);
    assert_eq!(
        r.git_ref.as_deref(),
        Some("--upload-pack=x"),
        "not asked to change"
    );
}

#[test]
fn edit_and_pin_on_a_hand_placed_repository_of_a_schema_2_store_raise_it_in_the_same_batch() {
    for op in ["edit", "pin"] {
        let (_dir, s) = v12();
        let good = repository_item(&format!(
            "git = \"{ADDRESS}\"\ngit_ref = \"main\"\ntitle = \"t\"\n"
        ));
        let item_id = place(&s, &good);
        assert_eq!(schema(&s), 2);
        let doc = DocPath::item(&item_id);
        let p = probe(&s);
        match op {
            "edit" => {
                edit(&s, &item_id, "r4m7qa", title_patch("edited"))
                    .unwrap()
                    .unwrap();
            }
            _ => {
                pin_to(&s, &item_id, "r4m7qa", ADDRESS, Some("main"), Some(PIN1))
                    .unwrap()
                    .unwrap();
            }
        }
        p.assert_wrote(&s, &[&doc, &DocPath::config()]);
        assert_eq!(schema(&s), 3, "{op}");
        assert!(s.inconsistent_levels().unwrap().is_empty());
    }
}

#[test]
fn a_patch_that_repeats_a_padded_or_blank_stored_part_is_not_a_change_of_it() {
    // The three stored forms of readable damage: a padded address, a padded branch, a blank one.
    let forms = [
        (format!(" {ADDRESS} "), "main".to_owned(), "padded address"),
        (ADDRESS.to_owned(), " main".to_owned(), "padded branch"),
        (ADDRESS.to_owned(), String::new(), "blank branch"),
    ];
    for (git, git_ref, form) in forms {
        let keys = format!(
            "git = \"{git}\"\ngit_ref = \"{git_ref}\"\ngit_pin = \"{PIN1}\"\ntitle = \"T\"\n"
        );
        let start = repository_item(&keys);
        let setup = || {
            let (dir, s) = v12();
            let item_id = place(&s, &start);
            (dir, s, item_id)
        };
        let doc = DocPath::item(&id(HOSTILE_ID));
        let kept = |s: &Store, item_id: &ItemId| {
            let r = resource(s, item_id, "r4m7qa");
            assert_eq!(r.git.as_deref(), Some(git.as_str()), "{form}: git");
            assert_eq!(
                r.git_ref.as_deref(),
                Some(git_ref.as_str()),
                "{form}: git_ref"
            );
            assert_eq!(r.git_pin.as_deref(), Some(PIN1), "{form}: git_pin");
            let now = text(s, &DocPath::item(item_id));
            for line in keys.lines().filter(|l| !l.starts_with("title")) {
                assert!(
                    now.contains(line),
                    "{form}: {line} stays byte for byte:\n{now}"
                );
            }
        };
        // What the patch carries back: the stored bytes as typed, and trimmed.
        let carried = [
            (git.clone(), Some(git_ref.clone())),
            (git.trim().to_owned(), Some(git_ref.trim().to_owned())),
            (
                git.clone(),
                (!git_ref.trim().is_empty()).then(|| git_ref.clone()),
            ),
        ];
        for (address, patch_ref) in carried {
            // A new title beside them: the title is written, the three keys are not.
            let (_dir, s, item_id) = setup();
            let patch = RepositoryPatch {
                address: Some(address.clone()),
                git_ref: Some(patch_ref.clone()),
                title: Some(Some("New title".into())),
                note: None,
            };
            let p = probe(&s);
            edit(&s, &item_id, "r4m7qa", patch).unwrap().unwrap();
            p.assert_wrote(&s, &[&doc, &DocPath::config()]);
            kept(&s, &item_id);
            let r = resource(&s, &item_id, "r4m7qa");
            assert_eq!(r.title.as_deref(), Some("New title"), "{form}");

            // Nothing else: no change, nothing written.
            let (_dir, s, item_id) = setup();
            let patch = RepositoryPatch {
                address: Some(address),
                git_ref: Some(patch_ref),
                ..Default::default()
            };
            let p = probe(&s);
            assert!(
                edit(&s, &item_id, "r4m7qa", patch).unwrap().is_none(),
                "{form}"
            );
            p.assert_untouched(&s);
            kept(&s, &item_id);
        }

        // A real change of either part still drops the pin and writes the new value trimmed.
        let (_dir, s, item_id) = setup();
        let patch = RepositoryPatch {
            address: Some(format!("  {OTHER}\n")),
            ..Default::default()
        };
        edit(&s, &item_id, "r4m7qa", patch).unwrap().unwrap();
        let r = resource(&s, &item_id, "r4m7qa");
        assert_eq!(r.git.as_deref(), Some(OTHER), "{form}");
        assert_eq!(r.git_pin, None, "{form}");

        let (_dir, s, item_id) = setup();
        let patch = RepositoryPatch {
            git_ref: Some(Some(" next ".into())),
            ..Default::default()
        };
        edit(&s, &item_id, "r4m7qa", patch).unwrap().unwrap();
        let r = resource(&s, &item_id, "r4m7qa");
        assert_eq!(r.git_ref.as_deref(), Some("next"), "{form}");
        assert_eq!(r.git_pin, None, "{form}");
        assert_eq!(
            r.git.as_deref(),
            Some(git.as_str()),
            "{form}: not asked to change"
        );
    }
}

#[test]
fn pin_repository_takes_the_stored_bytes_of_a_padded_part() {
    // A caller that read the item passes the stored address and branch as they are, padded or
    // not, so the byte-for-byte comparison never locks it out.
    let (_dir, s) = v12();
    let keys = format!("git = \" {ADDRESS} \"\ngit_ref = \" main\"\ntitle = \"T\"\n");
    let item_id = place(&s, &repository_item(&keys));
    let r = resource(&s, &item_id, "r4m7qa");
    pin_to(
        &s,
        &item_id,
        "r4m7qa",
        r.git.as_deref().unwrap(),
        r.git_ref.as_deref(),
        Some(PIN1),
    )
    .unwrap()
    .unwrap();
    let r = resource(&s, &item_id, "r4m7qa");
    assert_eq!(r.git_pin.as_deref(), Some(PIN1));
    assert_eq!(r.git.as_deref(), Some(format!(" {ADDRESS} ").as_str()));
}

// ----- pin_repository -----

#[test]
fn pin_repository_sets_replaces_clears_and_leaves_unchanged() {
    let (_dir, s) = v12();
    let note = id(NOTE);
    let rid = add(&s, &note, "git@example.org:team/noted_rs.git#main");
    let marker = text(&s, &DocPath::config());
    let p = probe(&s);

    let change = pin_to(&s, &note, &rid, ADDRESS, Some("main"), Some(PIN1))
        .unwrap()
        .unwrap();
    p.assert_wrote(&s, &[&DocPath::item(&note)]);
    assert_eq!(change.path, DocPath::item(&note));
    assert_eq!(change.actor, ACTOR);
    assert_eq!(resource(&s, &note, &rid).git_pin.as_deref(), Some(PIN1));
    assert_eq!(item(&s, &note).validate(), []);
    assert_eq!(text(&s, &DocPath::config()), marker);

    // A pin that is the stored one: nothing is written.
    let p = probe(&s);
    assert!(
        pin_to(&s, &note, &rid, ADDRESS, Some("main"), Some(PIN1))
            .unwrap()
            .is_none()
    );
    p.assert_untouched(&s);

    // Another commit replaces it; a 64-digit one is a pin too.
    let p = probe(&s);
    pin_to(&s, &note, &rid, ADDRESS, Some("main"), Some(PIN2))
        .unwrap()
        .unwrap();
    p.assert_wrote(&s, &[&DocPath::item(&note)]);
    assert_eq!(resource(&s, &note, &rid).git_pin.as_deref(), Some(PIN2));
    let long = "ab".repeat(32);
    pin_to(&s, &note, &rid, ADDRESS, Some("main"), Some(&long))
        .unwrap()
        .unwrap();
    assert_eq!(
        resource(&s, &note, &rid).git_pin.as_deref(),
        Some(long.as_str())
    );

    // `None` clears; clearing what is not there is no change.
    let p = probe(&s);
    pin_to(&s, &note, &rid, ADDRESS, Some("main"), None)
        .unwrap()
        .unwrap();
    p.assert_wrote(&s, &[&DocPath::item(&note)]);
    assert_eq!(resource(&s, &note, &rid).git_pin, None);
    let p = probe(&s);
    assert!(
        pin_to(&s, &note, &rid, ADDRESS, Some("main"), None)
            .unwrap()
            .is_none()
    );
    p.assert_untouched(&s);

    // The other parts of the resource are as they were.
    let r = resource(&s, &note, &rid);
    assert_eq!(
        (r.git.as_deref(), r.git_ref.as_deref()),
        (Some(ADDRESS), Some("main"))
    );
}

#[test]
fn pin_repository_for_a_default_branch_names_no_reference() {
    let (_dir, s) = v12();
    let note = id(NOTE);
    let rid = add(&s, &note, OTHER);
    pin_to(&s, &note, &rid, OTHER, None, Some(PIN1))
        .unwrap()
        .unwrap();
    assert_eq!(resource(&s, &note, &rid).git_pin.as_deref(), Some(PIN1));
    let p = probe(&s);
    let error = pin_to(&s, &note, &rid, OTHER, Some("main"), Some(PIN2)).unwrap_err();
    invalid(error, "resources[0].git", "the reference changed");
    p.assert_untouched(&s);
}

#[test]
fn pin_repository_refuses_another_address_or_branch_a_bad_pin_and_what_is_not_a_repository() {
    let (_dir, s) = v12();
    let todo = id(TODO);
    let rid = add(&s, &todo, "git@example.org:team/noted_rs.git#main");
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("notes.txt");
    fs::write(&path, b"text").unwrap();
    let stored = ops::import_file(&s, &path).unwrap();
    let (file, _) = ops::attach_file(&s, &todo, &stored, None, seen(&s, &todo), ACTOR).unwrap();
    let p = probe(&s);
    let key = "resources[1]";
    assert_eq!(item(&s, &todo).resources[1].id, rid);

    for (address, git_ref) in [
        (OTHER, Some("main")),
        (ADDRESS, Some("next")),
        (ADDRESS, None),
        ("git@example.org:team/noted_rs.git ", Some("main")),
        ("", Some("main")),
    ] {
        let error = pin_to(&s, &todo, &rid, address, git_ref, Some(PIN1)).unwrap_err();
        invalid(error, &format!("{key}.git"), "the reference changed");
        let error = pin_to(&s, &todo, &rid, address, git_ref, None).unwrap_err();
        invalid(error, &format!("{key}.git"), "the reference changed");
    }
    for bad in [
        "",
        "abc",
        "4F0B6A5E2D1C93A87B6E5D4C3B2A190807F6E5D4",
        "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d",
        "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5dg",
        "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4a",
        " 4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4",
        "main",
        "--upload-pack=x",
    ] {
        let sentence = check_pin(bad).unwrap_err().to_string();
        let error = pin_to(&s, &todo, &rid, ADDRESS, Some("main"), Some(bad)).unwrap_err();
        invalid(error, &format!("{key}.git_pin"), &sentence);
    }
    let error = pin_to(&s, &todo, LINK, ADDRESS, Some("main"), Some(PIN1)).unwrap_err();
    invalid(error, "resources[0].git", "a link is not a repository");
    let error = pin_to(&s, &todo, &file, ADDRESS, Some("main"), Some(PIN1)).unwrap_err();
    invalid(error, "resources[2].git", "a file is not a repository");
    let error = pin_to(&s, &todo, "nope00", ADDRESS, Some("main"), Some(PIN1)).unwrap_err();
    assert!(
        matches!(error, OpError::UnknownResource { .. }),
        "{error:?}"
    );
    let missing = id("01M8RQKRF80000000000000009");
    let change = PinChange {
        address: ADDRESS.into(),
        git_ref: Some("main".into()),
        pin: Some(PIN1.into()),
    };
    let error = ops::pin_repository(&s, &missing, &rid, change, Expect::Any, ACTOR).unwrap_err();
    assert!(matches!(error, OpError::NotFound(_)), "{error:?}");

    p.assert_untouched(&s);
    assert_eq!(resource(&s, &todo, &rid).git_pin, None);
}

// ----- the other ops -----

#[test]
fn set_archive_and_edit_resource_refuse_a_repository_and_write_nothing() {
    let (_dir, s) = v12();
    let todo = id(TODO);
    let rid = add(&s, &todo, "git@example.org:team/noted_rs.git#main");
    pin_to(&s, &todo, &rid, ADDRESS, Some("main"), Some(PIN1))
        .unwrap()
        .unwrap();
    let p = probe(&s);
    let blob = Hash::of(b"a copy");

    let error =
        ops::set_archive(&s, &todo, &rid, &blob, Some("t"), seen(&s, &todo), ACTOR).unwrap_err();
    invalid(
        error,
        "resources[1].archive",
        "a repository has no archived copy",
    );
    let sentence = "a repository is not a link or a file; edit it as a repository";
    for patch in [
        ResourcePatch::default(),
        ResourcePatch {
            title: Some(Some("t".into())),
            ..Default::default()
        },
        ResourcePatch {
            url: Some("https://example.org/".into()),
            ..Default::default()
        },
    ] {
        let error = ops::edit_resource(&s, &todo, &rid, patch, seen(&s, &todo), ACTOR).unwrap_err();
        invalid(error, "resources[1].git", sentence);
    }
    p.assert_untouched(&s);

    // The kind is told by `Resource::kind`, not by `file`: a resource with `git` and a `url`
    // (a whole-file edit can make one) is a repository for both ops.
    let both = repository_item(&format!(
        "git = \"{ADDRESS}\"\nurl = \"https://example.org/x\"\ntitle = \"t\"\n"
    ));
    let (_dir2, s2) = v12();
    let double = place(&s2, &both);
    assert_eq!(
        item(&s2, &double).resources[0].kind(),
        ResourceKind::Repository
    );
    let p = probe(&s2);
    let patch = ResourcePatch {
        url: Some("https://example.org/y".into()),
        ..Default::default()
    };
    let error = ops::edit_resource(&s2, &double, "r4m7qa", patch, Expect::Any, ACTOR).unwrap_err();
    invalid(error, "resources[0].git", sentence);
    let error =
        ops::set_archive(&s2, &double, "r4m7qa", &blob, None, Expect::Any, ACTOR).unwrap_err();
    invalid(
        error,
        "resources[0].archive",
        "a repository has no archived copy",
    );
    p.assert_untouched(&s2);

    // A link is edited and archived as before.
    ops::edit_resource(
        &s,
        &todo,
        LINK,
        ResourcePatch {
            title: Some(Some("Guide".into())),
            ..Default::default()
        },
        seen(&s, &todo),
        ACTOR,
    )
    .unwrap()
    .unwrap();
    ops::set_archive(&s, &todo, LINK, &blob, None, seen(&s, &todo), ACTOR).unwrap();
}

#[test]
fn remove_resource_and_set_resource_note_work_on_a_repository() {
    let (_dir, s) = v12();
    let note = id(NOTE);
    let rid = add(&s, &note, "git@example.org:team/noted_rs.git#main");
    pin_to(&s, &note, &rid, ADDRESS, Some("main"), Some(PIN1))
        .unwrap()
        .unwrap();
    let before = resource(&s, &note, &rid);

    let p = probe(&s);
    ops::set_resource_note(
        &s,
        &note,
        &rid,
        Some("see docs/".into()),
        seen(&s, &note),
        ACTOR,
    )
    .unwrap();
    p.assert_wrote(&s, &[&DocPath::item(&note)]);
    let after = resource(&s, &note, &rid);
    assert_eq!(after.note.as_deref(), Some("see docs/"));
    assert_eq!(
        (&after.git, &after.git_ref, &after.git_pin),
        (&before.git, &before.git_ref, &before.git_pin)
    );

    let p = probe(&s);
    ops::remove_resource(&s, &note, &rid, seen(&s, &note), ACTOR).unwrap();
    p.assert_wrote(&s, &[&DocPath::item(&note)]);
    assert!(item(&s, &note).resource(&rid).is_none());
    assert_eq!(schema(&s), 3, "the schema never goes down");
    assert!(s.inconsistent_levels().unwrap().is_empty());
}

// ----- who writes git_pin -----

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

// Whether a line of source writes a pin: assigns it, builds a resource with one, names the key
// as text, or takes it out by `&mut` or a mutating method.
//
// A line scan cannot see struct update syntax (`Resource { id, ..other.clone() }` copies the
// pin of `other` without naming it), a write through a `&mut Resource` alias under another
// name, or a pin that is moved into a variable and written on another line. The self-checks
// below show the forms that it does see.
fn writes_a_pin(line: &str) -> bool {
    let line = line.trim_start();
    if line.starts_with("//") || !line.contains("git_pin") {
        return false;
    }
    let assigned = line.contains("git_pin =") && !line.contains("git_pin ==");
    let built = line
        .split("git_pin:")
        .skip(1)
        .any(|rest| !rest.trim_start().starts_with("None"));
    let text = line.contains("\"git_pin");
    let mutated = [
        ".take()",
        ".replace(",
        ".insert(",
        ".get_or_insert",
        ".clone_from(",
        ".as_mut()",
        ".get_mut(",
        ".as_deref_mut(",
        "&mut",
    ]
    .iter()
    .any(|m| line.contains(m));
    assigned || built || text || mutated
}

#[test]
fn the_writes_of_git_pin_in_the_sources_are_pin_repository_alone() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut all = Vec::new();
    for entry in fs::read_dir(&crates).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            sources(&src, &mut all);
        }
    }
    assert!(all.len() > 50, "the sources are found: {}", all.len());

    // `ops` and `item` may write it; `merge/item.rs` builds the merged resource from the three
    // sides' own values and never makes a pin (`merge_resource`, the triple is one value).
    let allowed = |rel: &str| {
        rel == "noted-core/src/ops.rs"
            || rel.starts_with("noted-core/src/ops/")
            || rel == "noted-core/src/merge/item.rs"
    };
    let mut offenders = Vec::new();
    for path in &all {
        let rel = path
            .strip_prefix(&crates)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if allowed(&rel) {
            continue;
        }
        let source = fs::read_to_string(path).unwrap();
        // `item.rs` is scanned too: the struct's field, the writer of the key and the reader's
        // `fields.optional` are the three lines that name a pin; `normalize` or any other
        // function there must not set one.
        let source = if rel == "noted-core/src/item.rs" {
            source.split("\n#[cfg(test)]\n").next().unwrap().to_owned()
        } else {
            source
        };
        for (n, line) in source.lines().enumerate() {
            if rel == "noted-core/src/item.rs"
                && [
                    "pub git_pin: Option<String>,",
                    "self.optional(\"git_pin\", &resource.git_pin);",
                    "(fields.optional(\"git_ref\")?, fields.optional(\"git_pin\")?)",
                ]
                .contains(&line.trim())
            {
                continue;
            }
            if writes_a_pin(line) {
                offenders.push(format!("{rel}:{}: {}", n + 1, line.trim()));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "git_pin is written outside ops and item:\n{}",
        offenders.join("\n")
    );

    // Inside `ops`, one place gives a resource a pin that is not `None`: `pin_repository`'s.
    let mut givers = Vec::new();
    let mut ops_files = vec![crates.join("noted-core/src/ops.rs")];
    sources(&crates.join("noted-core/src/ops"), &mut ops_files);
    for path in ops_files {
        let source = fs::read_to_string(&path).unwrap();
        // The unit tests of a file are not code that runs.
        let source = source.split("\n#[cfg(test)]\nmod tests").next().unwrap();
        for line in source.lines().filter(|l| writes_a_pin(l)) {
            let line = line.trim();
            if !line.ends_with("git_pin: None,") && !line.ends_with("git_pin = None;") {
                givers.push(line.to_owned());
            }
        }
    }
    assert_eq!(
        givers,
        ["r.git_pin = change.pin.clone();"],
        "the one assignment of a pin that is not None"
    );

    // The detector sees what it should.
    assert!(writes_a_pin("    r.git_pin = Some(x);"));
    assert!(writes_a_pin("    git_pin: pin.clone(),"));
    assert!(writes_a_pin("    let k = \"git_pin\";"));
    assert!(writes_a_pin("    let p = &mut r.git_pin;"));
    assert!(writes_a_pin("    r.git_pin.take();"));
    assert!(writes_a_pin("    r.git_pin.clone_from(x);"));
    assert!(writes_a_pin(
        "    if let Some(p) = r.git_pin.as_mut() { p.push('0') }"
    ));
    assert!(writes_a_pin(
        "    if let Some(p) = map.get_mut(\"x\") { r.git_pin = p; }"
    ));
    assert!(writes_a_pin(
        "    r.git_pin.get_or_insert_with(String::new);"
    ));
    assert!(writes_a_pin("    r.git_pin.insert(String::new());"));
    assert!(writes_a_pin("    let old = r.git_pin.replace(x);"));
    assert!(writes_a_pin("    let p = r.git_pin.as_deref_mut();"));
    assert!(!writes_a_pin("    git_pin: None,"));
    assert!(!writes_a_pin("    let p = r.git_pin.as_deref();"));
    assert!(!writes_a_pin("    if a.git_pin == b.git_pin {"));
    assert!(!writes_a_pin("    // r.git_pin = x"));
}
