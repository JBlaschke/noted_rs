//! `ops::replace_stages` (one write for a whole stage list, D47) and `NewItem::own_stages`
//! (a todo that starts with no workflow, Q42), on copies of the fixture stores.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use noted_core::events::{self, Event, EventKind};
use noted_core::limits::{MAX_STAGE_NAME_CHARS, MAX_STAGE_NEEDS};
use noted_core::ops::{self, NewItem, OpError, StageDraft, StagesEdit};
use noted_core::{
    Change, DocPath, Expect, Hash, Index, Item, ItemId, Kind, Stage, StageStatus, Store,
    StoreError, TodoState,
};
use proptest::prelude::*;
use tempfile::TempDir;

const ACTOR: &str = "replace-test";
/// A todo of `store-v12`: `s20001` done (with a note), `s20002` in progress, `s20003` not started.
const LOVELACE: &str = "01M8RQKSEG0000000000000002";
/// A todo of `store-v12`: three stages, none started, with needs.
const HOPPER: &str = "01M8RQKTDR0000000000000003";
/// A note of `store-v12`.
const NOTE: &str = "01M8RQKRF80000000000000001";
/// A todo of `store-basic` (schema 1) with the one stage `x0n4ke`.
const BASIC: &str = "01M9FFQXW3BXVFA0N05TY65W3N";

// Include private files (especially the journal) as well as every synced file.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, sub: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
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
    let mut out = BTreeMap::new();
    walk(root, Path::new(""), &mut out);
    out
}

fn copy(name: &str) -> TempDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    let dir = tempfile::tempdir().unwrap();
    for (rel, bytes) in files(&source) {
        let dest = dir.path().join(rel);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, bytes).unwrap();
    }
    dir
}

fn fixture(name: &str) -> (TempDir, Store) {
    let dir = copy(name);
    let store = Store::open(dir.path()).unwrap();
    (dir, store)
}

/// A copy of a fixture in which the text of one item is changed by hand before the store opens.
fn fixture_edited(name: &str, item: &str, change: impl FnOnce(&str) -> String) -> (TempDir, Store) {
    let dir = copy(name);
    let path = dir.path().join(DocPath::item(&id_of(item)).as_str());
    let text = fs::read_to_string(&path).unwrap();
    let edited = change(&text);
    assert_ne!(edited, text, "the edit found nothing to change");
    fs::write(path, edited).unwrap();
    let store = Store::open(dir.path()).unwrap();
    (dir, store)
}

fn id_of(id: &str) -> ItemId {
    id.parse().unwrap()
}

fn item_of(s: &Store, id: &ItemId) -> (Item, Hash) {
    ops::load_item(s, id).unwrap()
}

fn stages_of(item: &Item) -> &[Stage] {
    &item.todo.as_ref().unwrap().stages
}

fn seen(s: &Store, id: &ItemId) -> Expect {
    Expect::Hash(item_of(s, id).1)
}

fn read(s: &Store, path: &DocPath) -> String {
    String::from_utf8(s.read(path).unwrap().unwrap().0).unwrap()
}

fn events_of(s: &Store, id: &ItemId) -> Vec<Event> {
    s.read(&DocPath::events(id))
        .unwrap()
        .map(|(bytes, _)| events::parse(&bytes))
        .unwrap_or_default()
}

/// The stage list as it is stored, as a draft that changes nothing; a stage's key is its id.
fn current(item: &Item) -> Vec<StageDraft> {
    stages_of(item)
        .iter()
        .map(|stage| StageDraft {
            key: stage.id.clone(),
            id: Some(stage.id.clone()),
            name: stage.name.clone(),
            needs: stage.needs.clone(),
        })
        .collect()
}

fn draft(key: &str, id: Option<&str>, name: &str, needs: &[&str]) -> StageDraft {
    StageDraft {
        key: key.into(),
        id: id.map(Into::into),
        name: name.into(),
        needs: needs.iter().map(|need| (*need).into()).collect(),
    }
}

fn replace(
    s: &Store,
    id: &ItemId,
    drafts: Vec<StageDraft>,
    expect: Expect,
) -> Result<Option<Change>, OpError> {
    ops::replace_stages(s, id, drafts, expect, ACTOR)
}

/// Runs `op` and names the docs whose bytes it changed, created or removed (not `.noted/`).
fn docs_changed<T>(s: &Store, op: impl FnOnce() -> T) -> (T, BTreeSet<String>) {
    let before = files(s.dir());
    let result = op();
    let after = files(s.dir());
    let paths = after
        .iter()
        .filter(|(path, bytes)| before.get(*path) != Some(*bytes))
        .map(|(path, _)| path)
        .chain(before.keys().filter(|path| !after.contains_key(*path)))
        .filter(|path| !path.starts_with(".noted"))
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .collect();
    (result, paths)
}

fn paths(docs: &[&DocPath]) -> BTreeSet<String> {
    docs.iter().map(|doc| doc.as_str().to_owned()).collect()
}

/// The docs of the journal entries after `head`, in order.
fn journal(s: &Store, head: u64) -> Vec<String> {
    s.changes_since(head, 16)
        .unwrap()
        .changes
        .into_iter()
        .map(|change| change.path.as_str().to_owned())
        .collect()
}

/// A refused call: the error, with every file (the journal too) as it was.
fn refused(s: &Store, id: &ItemId, drafts: Vec<StageDraft>, expect: Expect) -> OpError {
    let before = files(s.dir());
    let error = replace(s, id, drafts, expect).unwrap_err();
    assert_eq!(files(s.dir()), before, "refusal wrote files: {error}");
    error
}

fn invalid_keys(error: &OpError) -> Vec<&str> {
    match error {
        OpError::Invalid(problems) => problems.iter().map(|p| p.key.as_str()).collect(),
        other => panic!("not an Invalid: {other:?}"),
    }
}

/// Everything of the item except the stages and the item's own time.
fn without_stages(item: &Item, as_in: &Item) -> Vec<u8> {
    let mut item = item.clone();
    item.todo.as_mut().unwrap().stages = stages_of(as_in).to_vec();
    item.updated = as_in.updated;
    item.to_bytes()
}

#[test]
fn a_kept_stage_keeps_status_note_and_time_and_a_new_one_starts_not_started() {
    let (_dir, s) = fixture("store-v12");
    let id = id_of(LOVELACE);
    let (before, hash) = item_of(&s, &id);
    let mut drafts = current(&before);
    drafts.push(draft("new", None, "  Archive the mail  ", &["s20003"]));
    let head = s.plan_head().unwrap();

    let (result, written) = docs_changed(&s, || replace(&s, &id, drafts, Expect::Hash(hash)));
    let change = result.unwrap().unwrap();

    let item = DocPath::item(&id);
    assert_eq!(change.path, item);
    assert_eq!(written, paths(&[&item]));
    assert_eq!(journal(&s, head), [item.as_str()]);
    let (after, _) = item_of(&s, &id);
    let (old, new) = (stages_of(&before), stages_of(&after));
    assert_eq!(new.len(), 4);
    assert_eq!(&new[..3], old, "status, note, needs and time are kept");
    assert_eq!(old[0].status, StageStatus::Done);
    assert!(old[0].note.as_deref().unwrap().contains("printf approved"));
    assert_eq!(old[1].status, StageStatus::InProgress);
    let added = &new[3];
    assert_eq!(added.name, "Archive the mail");
    assert_eq!(added.status, StageStatus::NotStarted);
    assert_eq!(added.note, None);
    assert_eq!(added.needs, ["s20003"]);
    assert_eq!(added.updated, Some(after.updated));
    assert!(!added.id.is_empty() && old.iter().all(|stage| stage.id != added.id));
    assert_eq!(
        after.todo.as_ref().unwrap().workflow.as_deref(),
        Some("onboarding")
    );
    assert_eq!(after.todo.as_ref().unwrap().state, TodoState::Open);
    assert_eq!(without_stages(&after, &before), before.to_bytes());
}

#[test]
fn a_changed_name_or_needs_set_the_time_and_nothing_else_of_the_stage_changes() {
    let (_dir, s) = fixture("store-v12");
    let id = id_of(LOVELACE);
    let (before, hash) = item_of(&s, &id);
    let mut drafts = current(&before);
    drafts[1].name = "Provision the Slurm account".into();
    drafts[2].needs = vec!["s20001".into()];

    let (result, written) = docs_changed(&s, || replace(&s, &id, drafts, Expect::Hash(hash)));
    result.unwrap().unwrap();

    assert_eq!(written, paths(&[&DocPath::item(&id)]));
    let (after, _) = item_of(&s, &id);
    let (old, new) = (stages_of(&before), stages_of(&after));
    assert_eq!(new[0], old[0], "an untouched stage keeps its time");
    // a name changed: status, note and needs are the old ones
    assert_eq!(new[1].name, "Provision the Slurm account");
    assert_eq!(new[1].status, StageStatus::InProgress);
    assert_eq!(new[1].note, old[1].note);
    assert_eq!(new[1].needs, old[1].needs);
    assert_eq!(new[1].updated, Some(after.updated));
    // needs changed: name and status are the old ones
    assert_eq!(new[2].name, old[2].name);
    assert_eq!(new[2].status, StageStatus::NotStarted);
    assert_eq!(new[2].needs, ["s20001"]);
    assert_eq!(new[2].updated, Some(after.updated));
    assert_eq!(without_stages(&after, &before), before.to_bytes());
}

#[test]
fn the_order_is_the_drafts_and_a_key_names_a_stage_that_is_new() {
    let (_dir, s) = fixture("store-v12");
    let id = id_of(HOPPER);
    let (before, hash) = item_of(&s, &id);
    let mut reversed = current(&before);
    reversed.reverse();
    replace(&s, &id, reversed, Expect::Hash(hash))
        .unwrap()
        .unwrap();
    let (after, hash) = item_of(&s, &id);
    let ids: Vec<_> = stages_of(&after)
        .iter()
        .map(|stage| stage.id.as_str())
        .collect();
    assert_eq!(ids, ["s30003", "s30002", "s30001"]);
    assert_eq!(stages_of(&after)[0].needs, ["s30001", "s30002"]);

    // The key of a new stage is what the others name, and it becomes a fresh id.
    let drafts = vec![
        draft("first", None, "First", &[]),
        draft("a", Some("s30001"), "Request Okta PAM OPA", &["first"]),
        draft("b", Some("s30002"), "Provision Slurm account", &["a"]),
        draft("c", Some("s30003"), "Send welcome mail", &["b", "a"]),
    ];
    replace(&s, &id, drafts, Expect::Hash(hash))
        .unwrap()
        .unwrap();
    let (after, _) = item_of(&s, &id);
    let stages = stages_of(&after);
    let names: Vec<_> = stages.iter().map(|stage| stage.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "First",
            "Request Okta PAM OPA",
            "Provision Slurm account",
            "Send welcome mail"
        ]
    );
    let fresh = &stages[0].id;
    assert!(!["s30001", "s30002", "s30003"].contains(&fresh.as_str()));
    assert_eq!(stages[1].needs, [fresh.as_str()]);
    assert_eq!(stages[2].needs, ["s30001"]);
    assert_eq!(stages[3].needs, ["s30001", "s30002"]);
}

#[test]
fn a_removed_stage_takes_its_status_and_note_and_the_needs_on_it_with_it() {
    let (_dir, s) = fixture("store-v12");
    let id = id_of(LOVELACE);
    let (before, hash) = item_of(&s, &id);
    assert!(read(&s, &DocPath::item(&id)).contains("Waiting for the project code"));
    let drafts = vec![
        draft("a", Some("s20001"), "Request Okta PAM OPA", &[]),
        draft("c", Some("s20003"), "Send welcome mail", &["a"]),
    ];
    let head = s.plan_head().unwrap();

    let (result, written) = docs_changed(&s, || replace(&s, &id, drafts, Expect::Hash(hash)));
    result.unwrap().unwrap();

    // The derived state stays open, so the log is not touched.
    assert_eq!(written, paths(&[&DocPath::item(&id)]));
    assert_eq!(journal(&s, head), [DocPath::item(&id).as_str()]);
    let (after, _) = item_of(&s, &id);
    let ids: Vec<_> = stages_of(&after)
        .iter()
        .map(|stage| stage.id.as_str())
        .collect();
    assert_eq!(ids, ["s20001", "s20003"]);
    assert_eq!(stages_of(&after)[1].needs, ["s20001"]);
    assert_eq!(stages_of(&after)[0], stages_of(&before)[0]);
    let raw = read(&s, &DocPath::item(&id));
    assert!(!raw.contains("s20002") && !raw.contains("Waiting for the project code"));
    assert_eq!(without_stages(&after, &before), before.to_bytes());
}

#[test]
fn a_draft_that_is_the_stored_list_is_none_and_writes_nothing() {
    for (name, item) in [
        ("store-v12", LOVELACE),
        ("store-v12", HOPPER),
        ("store-basic", BASIC),
    ] {
        let (_dir, s) = fixture(name);
        let id = id_of(item);
        let (before, hash) = item_of(&s, &id);
        let head = s.plan_head().unwrap();
        let files_before = files(s.dir());

        let same = current(&before);
        assert_eq!(
            replace(&s, &id, same.clone(), Expect::Hash(hash)).unwrap(),
            None
        );

        // Other keys, padded names and needs given twice and out of order are the same list.
        let rekeyed: Vec<_> = same
            .iter()
            .enumerate()
            .map(|(n, d)| StageDraft {
                key: format!("k{n}"),
                id: d.id.clone(),
                name: format!("  {}\t", d.name),
                needs: d
                    .needs
                    .iter()
                    .rev()
                    .chain(&d.needs)
                    .map(|need| format!("k{}", same.iter().position(|o| o.key == *need).unwrap()))
                    .collect(),
            })
            .collect();
        assert_eq!(replace(&s, &id, rekeyed, Expect::Hash(hash)).unwrap(), None);

        assert_eq!(files(s.dir()), files_before, "{item}");
        assert_eq!(s.plan_head().unwrap(), head);
    }
}

#[test]
fn a_refused_draft_writes_nothing_and_says_why() {
    let (_dir, s) = fixture("store-v12");
    let id = id_of(LOVELACE);
    let (item, hash) = item_of(&s, &id);
    let base = current(&item);
    let expect = Expect::Hash(hash);

    let with = |change: &dyn Fn(&mut Vec<StageDraft>)| {
        let mut drafts = base.clone();
        change(&mut drafts);
        drafts
    };

    // An empty list is what removing the only stage of a todo comes to.
    assert!(matches!(
        refused(&s, &id, vec![], expect),
        OpError::LastStage
    ));

    let error = refused(&s, &id, with(&|d| d[1].key = String::new()), expect);
    assert_eq!(invalid_keys(&error), ["todo.stages[1].key"]);
    let error = refused(&s, &id, with(&|d| d[2].key = d[0].key.clone()), expect);
    assert_eq!(invalid_keys(&error), ["todo.stages[2].key"]);

    let error = refused(&s, &id, with(&|d| d[1].id = Some("nope".into())), expect);
    assert!(
        matches!(&error, OpError::UnknownStage { item, stage } if *item == id && stage == "nope")
    );
    let error = refused(&s, &id, with(&|d| d[2].id = d[1].id.clone()), expect);
    assert_eq!(invalid_keys(&error), ["todo.stages[2].id"]);

    // A need must name a draft: a removed stage cannot stay named.
    let error = refused(
        &s,
        &id,
        with(&|d| {
            d.remove(1);
            d[1].needs = vec!["s20001".into(), "s20002".into()];
        }),
        expect,
    );
    assert_eq!(invalid_keys(&error), ["todo.stages[1].needs"]);
    let error = refused(&s, &id, with(&|d| d[1].needs.push("ghost".into())), expect);
    assert_eq!(invalid_keys(&error), ["todo.stages[1].needs"]);

    // The shared checks of `edit_stages`: a cycle, and a need on itself, which names the row of
    // the draft (a stage that is new has no id to name).
    let error = refused(
        &s,
        &id,
        with(&|d| d[0].needs = vec!["s20003".into()]),
        expect,
    );
    assert!(
        matches!(&error, OpError::StageCycle { stages }
            if stages.iter().any(|n| n == "Request Okta PAM OPA")
                && stages.iter().any(|n| n == "Send welcome mail")),
        "{error:?}"
    );
    let error = refused(
        &s,
        &id,
        with(&|d| d[0].needs = vec!["s20001".into()]),
        expect,
    );
    assert_eq!(invalid_keys(&error), ["todo.stages[0].needs"]);

    // Three stages of the item, then MAX + 1 new ones and the hub that needs them all.
    let error = refused(
        &s,
        &id,
        with(&|d| {
            let keys: Vec<_> = (0..=MAX_STAGE_NEEDS).map(|n| format!("n{n}")).collect();
            d.extend(keys.iter().map(|key| draft(key, None, key, &[])));
            d.push(StageDraft {
                needs: keys.clone(),
                ..draft("hub", None, "Hub", &[])
            });
        }),
        expect,
    );
    assert_eq!(
        invalid_keys(&error),
        [format!("todo.stages[{}].needs", 3 + MAX_STAGE_NEEDS + 1)]
    );
    assert!(
        error.to_string().contains(&MAX_STAGE_NEEDS.to_string()),
        "{error}"
    );

    // The name is checked by the shared write path, after it is trimmed.
    for name in [
        "".to_owned(),
        " \t ".to_owned(),
        "two\nlines".to_owned(),
        "x".repeat(MAX_STAGE_NAME_CHARS + 1),
    ] {
        let error = refused(&s, &id, with(&|d| d[1].name = name.clone()), expect);
        assert_eq!(invalid_keys(&error), ["todo.stages[1].name"], "{name:?}");
    }
    let longest = "x".repeat(MAX_STAGE_NAME_CHARS);
    replace(
        &s,
        &id,
        with(&|d| d[1].name = format!(" {longest} ")),
        expect,
    )
    .unwrap()
    .unwrap();
}

fn messages(error: &OpError) -> Vec<&str> {
    match error {
        OpError::Invalid(problems) => problems.iter().map(|p| p.message.as_str()).collect(),
        other => panic!("not an Invalid: {other:?}"),
    }
}

#[test]
fn a_need_on_itself_or_too_many_needs_name_the_row_of_the_draft_and_no_id() {
    let (_dir, s) = fixture("store-v12");
    let id = id_of(LOVELACE);
    let (item, hash) = item_of(&s, &id);
    let base = current(&item);
    let expect = Expect::Hash(hash);

    // A new stage that needs itself by its own key: the row of the draft, and a sentence with
    // the name, where the fresh id is not known to anyone.
    let mut drafts = base.clone();
    drafts.push(draft("me", None, "  Archive ", &["me"]));
    let error = refused(&s, &id, drafts, expect);
    assert_eq!(invalid_keys(&error), ["todo.stages[3].needs"]);
    assert_eq!(
        messages(&error),
        ["the stage \"Archive\" cannot need itself"]
    );

    // A kept stage that needs itself: the same refusal. `check_stages` would have refused it
    // as `todo.stages[s20001].needs`; it is the same row of the draft now, also under a key
    // that is not the id.
    let mut drafts = base.clone();
    drafts[0].needs = vec!["s20001".into()];
    let error = refused(&s, &id, drafts, expect);
    assert_eq!(invalid_keys(&error), ["todo.stages[0].needs"]);
    assert_eq!(
        messages(&error),
        ["the stage \"Request Okta PAM OPA\" cannot need itself"]
    );
    let mut drafts = base.clone();
    drafts[2].key = "last".into();
    drafts[2].needs = vec!["s20001".into(), "last".into()];
    drafts[0].key = "s20001".into();
    drafts[1].needs = vec!["s20001".into()];
    let error = refused(&s, &id, drafts, expect);
    assert_eq!(invalid_keys(&error), ["todo.stages[2].needs"]);

    // More than MAX_STAGE_NEEDS distinct needs on a new stage.
    let keys: Vec<String> = (0..=MAX_STAGE_NEEDS).map(|n| format!("n{n}")).collect();
    let with_hub = |needs: Vec<String>| {
        let mut drafts = base.clone();
        drafts.extend(keys.iter().map(|key| draft(key, None, key, &[])));
        drafts.push(StageDraft {
            needs,
            ..draft("hub", None, "Hub", &[])
        });
        drafts
    };
    let error = refused(&s, &id, with_hub(keys.clone()), expect);
    assert_eq!(
        invalid_keys(&error),
        [format!("todo.stages[{}].needs", 3 + keys.len())]
    );
    assert_eq!(
        messages(&error),
        [format!(
            "at most {MAX_STAGE_NEEDS} distinct prerequisites are allowed"
        )]
    );

    // The limit counts distinct needs: MAX of them, given twice, are fine.
    let mut twice = keys[..MAX_STAGE_NEEDS].to_vec();
    twice.extend_from_within(..);
    replace(&s, &id, with_hub(twice), expect).unwrap().unwrap();
    let (after, _) = item_of(&s, &id);
    assert_eq!(
        stages_of(&after).last().unwrap().needs.len(),
        MAX_STAGE_NEEDS
    );
}

#[test]
fn a_kept_stage_that_already_needs_itself_is_not_refused_for_it() {
    let (_dir, s) = fixture_edited("store-v12", HOPPER, |text| {
        text.replace(
            "needs = [\"s30001\"]\n",
            "needs = [\"s30001\", \"s30002\"]\n",
        )
    });
    let id = id_of(HOPPER);
    let (before, hash) = item_of(&s, &id);
    assert_eq!(stages_of(&before)[1].needs, ["s30001", "s30002"]);

    let mut drafts = current(&before);
    drafts[0].name = "Ask for the account".into();
    replace(&s, &id, drafts, Expect::Hash(hash))
        .unwrap()
        .unwrap();
    let (after, hash) = item_of(&s, &id);
    assert_eq!(stages_of(&after)[1], stages_of(&before)[1]);

    // A second stage that comes to need itself is refused, as the first one would be new.
    let mut drafts = current(&after);
    drafts[2].needs.push("s30003".into());
    let error = refused(&s, &id, drafts, Expect::Hash(hash));
    assert_eq!(invalid_keys(&error), ["todo.stages[2].needs"]);
}

#[test]
fn a_kept_stage_over_the_needs_limit_is_refused_only_when_it_grows() {
    let (_dir, s) = fixture("store-v12");
    let id = id_of(LOVELACE);
    let mut item = item_of(&s, &id).0;
    let ids: Vec<String> = (0..MAX_STAGE_NEEDS + 3)
        .map(|n| format!("x{n:05}"))
        .collect();
    let todo = item.todo.as_mut().unwrap();
    for stage_id in &ids {
        let mut stage = Stage::new("step");
        stage.id.clone_from(stage_id);
        todo.stages.push(stage);
    }
    todo.stages[0].needs = ids[..MAX_STAGE_NEEDS + 2].to_vec();
    fs::write(s.dir().join(DocPath::item(&id).as_str()), item.to_bytes()).unwrap();
    s.reconcile().unwrap();
    let (item, hash) = item_of(&s, &id);
    assert_eq!(stages_of(&item)[0].needs.len(), MAX_STAGE_NEEDS + 2);
    let base = current(&item);
    let expect = Expect::Hash(hash);

    // It grows by one: refused, with the row of the draft.
    let mut drafts = base.clone();
    drafts[0].needs = ids[..MAX_STAGE_NEEDS + 3].to_vec();
    let error = refused(&s, &id, drafts, expect);
    assert_eq!(invalid_keys(&error), ["todo.stages[0].needs"]);

    // A draft that leaves it alone is written; stored damage is no reason to refuse.
    let mut drafts = base.clone();
    drafts[1].name = "Provision the account".into();
    replace(&s, &id, drafts, expect).unwrap().unwrap();
    let (after, hash) = item_of(&s, &id);
    assert_eq!(stages_of(&after)[0], stages_of(&item)[0]);
    assert_eq!(stages_of(&after)[1].name, "Provision the account");

    // It shrinks and is still over the limit: accepted, and the time of the stage is set.
    let mut drafts = current(&after);
    drafts[0].needs = ids[..MAX_STAGE_NEEDS + 1].to_vec();
    replace(&s, &id, drafts, Expect::Hash(hash))
        .unwrap()
        .unwrap();
    let (after, _) = item_of(&s, &id);
    assert_eq!(stages_of(&after)[0].needs, ids[..MAX_STAGE_NEEDS + 1]);
    assert_eq!(stages_of(&after)[0].updated, Some(after.updated));
}

#[test]
fn a_kept_stage_keeps_the_keys_that_this_version_does_not_know() {
    let (_dir, s) = fixture_edited("store-v12", HOPPER, |text| {
        text.replace(
            "id = \"s30002\"\n",
            "id = \"s30002\"\nfuture_key = \"kept\"\n",
        )
    });
    let id = id_of(HOPPER);
    let (before, hash) = item_of(&s, &id);
    let stored = stages_of(&before)[1].clone();
    assert_eq!(
        stored.extra.get("future_key").unwrap().as_str(),
        Some("kept")
    );

    // The stage is renamed, loses its need and goes first, all in one draft.
    let mut drafts = current(&before);
    drafts[1].name = "Provision the Slurm account".into();
    drafts[1].needs = vec![];
    drafts.swap(0, 1);
    replace(&s, &id, drafts, Expect::Hash(hash))
        .unwrap()
        .unwrap();
    let (after, hash) = item_of(&s, &id);
    let kept = &stages_of(&after)[0];
    assert_eq!(kept.id, "s30002");
    assert_eq!(kept.name, "Provision the Slurm account");
    assert!(kept.needs.is_empty());
    assert_eq!(kept.note, stored.note);
    assert_eq!(kept.extra, stored.extra);
    assert!(read(&s, &DocPath::item(&id)).contains("future_key = \"kept\"\n"));

    // Another stage is renamed and this one is left alone.
    let mut drafts = current(&after);
    drafts[1].name = "Request the account".into();
    replace(&s, &id, drafts, Expect::Hash(hash))
        .unwrap()
        .unwrap();
    let (last, _) = item_of(&s, &id);
    assert_eq!(stages_of(&last)[0], *kept);
    assert!(read(&s, &DocPath::item(&id)).contains("future_key = \"kept\"\n"));
}

#[test]
fn a_removed_stage_that_others_need_moves_no_time_of_theirs() {
    let by_steps = fixture("store-v12");
    let by_draft = fixture("store-v12");
    let id = id_of(LOVELACE);
    let (before, hash) = item_of(&by_draft.1, &id);
    assert_eq!(stages_of(&before)[2].needs, ["s20001", "s20002"]);
    assert_eq!(stages_of(&before)[2].updated, None);

    ops::edit_stages(
        &by_steps.1,
        &id,
        StagesEdit::Remove {
            stage: "s20002".into(),
        },
        seen(&by_steps.1, &id),
        ACTOR,
    )
    .unwrap();
    let drafts = vec![
        draft("a", Some("s20001"), "Request Okta PAM OPA", &[]),
        draft("c", Some("s20003"), "Send welcome mail", &["a"]),
    ];
    replace(&by_draft.1, &id, drafts, Expect::Hash(hash))
        .unwrap()
        .unwrap();

    let (stepped, _) = item_of(&by_steps.1, &id);
    let (drafted, _) = item_of(&by_draft.1, &id);
    assert_eq!(stages_of(&drafted)[1].needs, ["s20001"]);
    assert_eq!(
        stages_of(&drafted)[1].updated,
        None,
        "the dependent's time did not move"
    );
    assert_eq!(stages_of(&drafted), stages_of(&stepped));
    assert_eq!(stages_of(&drafted)[0], stages_of(&before)[0]);

    // A need that is also set differently in the same draft is an edit.
    let (dir, s) = fixture("store-v12");
    let _keep = dir;
    let (before, hash) = item_of(&s, &id);
    let drafts = vec![
        draft("a", Some("s20001"), "Request Okta PAM OPA", &[]),
        draft("c", Some("s20003"), "Send welcome mail", &[]),
    ];
    replace(&s, &id, drafts, Expect::Hash(hash))
        .unwrap()
        .unwrap();
    let (after, _) = item_of(&s, &id);
    assert!(stages_of(&after)[1].needs.is_empty());
    assert_eq!(stages_of(&after)[1].updated, Some(after.updated));
    assert_eq!(stages_of(&after)[0], stages_of(&before)[0]);
}

#[test]
fn a_list_equal_to_the_stored_one_in_normal_form_is_none_when_the_stored_bytes_are_not() {
    // Stored needs out of order and given twice, and a stored name with padding.
    let (_dir, s) = fixture_edited("store-v12", HOPPER, |text| {
        text.replace(
            "needs = [\"s30001\", \"s30002\"]",
            "needs = [\"s30002\", \"s30001\", \"s30002\"]",
        )
        .replace(
            "name = \"Send welcome mail\"",
            "name = \" Send welcome mail \"",
        )
    });
    let id = id_of(HOPPER);
    let (before, hash) = item_of(&s, &id);
    assert_eq!(stages_of(&before)[2].needs, ["s30002", "s30001", "s30002"]);
    assert_eq!(stages_of(&before)[2].name, " Send welcome mail ");
    let head = s.plan_head().unwrap();
    let files_before = files(s.dir());

    // The draft as stored, and the same list in normal form.
    let as_stored = current(&before);
    assert_eq!(
        replace(&s, &id, as_stored, Expect::Hash(hash)).unwrap(),
        None
    );
    let mut normal = current(&before);
    normal[2].name = "Send welcome mail".into();
    normal[2].needs = vec!["s30001".into(), "s30002".into()];
    assert_eq!(replace(&s, &id, normal, Expect::Hash(hash)).unwrap(), None);
    assert_eq!(files(s.dir()), files_before);
    assert_eq!(s.plan_head().unwrap(), head);

    // A draft that changes something else writes the list in normal form, and that is no edit
    // of the stage: its time stays as it was.
    let mut drafts = current(&before);
    drafts[0].name = "Ask for the account".into();
    replace(&s, &id, drafts, Expect::Hash(hash))
        .unwrap()
        .unwrap();
    let (after, _) = item_of(&s, &id);
    assert_eq!(stages_of(&after)[2].name, "Send welcome mail");
    assert_eq!(stages_of(&after)[2].needs, ["s30001", "s30002"]);
    assert_eq!(stages_of(&after)[2].updated, None);
    assert_eq!(stages_of(&after)[0].updated, Some(after.updated));
}

#[test]
fn a_stale_expect_writes_nothing_and_is_checked_first() {
    let (_dir, s) = fixture("store-v12");
    let id = id_of(LOVELACE);
    let path = DocPath::item(&id);
    let (item, old) = item_of(&s, &id);
    ops::edit_stages(
        &s,
        &id,
        StagesEdit::Rename {
            stage: "s20003".into(),
            name: "Send the mail".into(),
        },
        Expect::Hash(old),
        ACTOR,
    )
    .unwrap();
    let (changed, current_hash) = item_of(&s, &id);
    let mut drafts = current(&changed);
    drafts.push(draft("new", None, "Archive", &[]));

    let stale = |error: OpError| {
        assert!(
            matches!(&error, OpError::Store(StoreError::Stale { path: p, current })
                if *p == path && *current == Some(current_hash)),
            "{error:?}"
        );
    };
    stale(refused(&s, &id, drafts, Expect::Hash(old)));
    // Even an unchanged draft is stale, and the version comes before every other refusal.
    stale(refused(&s, &id, current(&item), Expect::Hash(old)));
    stale(refused(&s, &id, vec![], Expect::Hash(old)));
    stale(refused(
        &s,
        &id,
        vec![draft("", None, "", &["x"])],
        Expect::Hash(old),
    ));
    // A note is stale as well when the version is wrong, and `NotATodo` when it is right.
    let note = id_of(NOTE);
    let wrong = Expect::Hash(Hash::of(b"not the bytes of the note"));
    let error = refused(&s, &note, vec![draft("a", None, "A", &[])], wrong);
    assert!(
        matches!(&error, OpError::Store(StoreError::Stale { .. })),
        "{error:?}"
    );
}

#[test]
fn a_note_is_not_a_todo() {
    let (_dir, s) = fixture("store-v12");
    let note = id_of(NOTE);
    let expect = seen(&s, &note);
    for drafts in [vec![draft("a", None, "A", &[])], vec![]] {
        let error = refused(&s, &note, drafts, expect);
        assert!(matches!(error, OpError::NotATodo(id) if id == note));
    }
    let missing = id_of("01M8RQKQG00000000000000999");
    let error = replace(&s, &missing, vec![], Expect::Absent).unwrap_err();
    assert!(!matches!(error, OpError::NotATodo(_)), "{error:?}");
}

#[test]
fn removing_the_last_unfinished_stage_finishes_the_todo_in_the_same_batch() {
    let (_dir, s) = fixture("store-v12");
    let id = id_of(LOVELACE);
    let (before, hash) = item_of(&s, &id);
    let log_before = events_of(&s, &id);
    assert_eq!(log_before.len(), 4);
    let head = s.plan_head().unwrap();
    let only = vec![draft("a", Some("s20001"), "Request Okta PAM OPA", &[])];

    let (result, written) = docs_changed(&s, || replace(&s, &id, only, Expect::Hash(hash)));
    result.unwrap().unwrap();

    let (item, log) = (DocPath::item(&id), DocPath::events(&id));
    assert_eq!(written, paths(&[&item, &log]));
    assert_eq!(journal(&s, head), [item.as_str(), log.as_str()]);
    let (after, _) = item_of(&s, &id);
    assert_eq!(after.todo.as_ref().unwrap().state, TodoState::Done);
    let events = events_of(&s, &id);
    assert_eq!(events.len(), 5);
    assert!(
        events
            .iter()
            .zip(&log_before)
            .all(|(new, old)| new.kind == old.kind)
    );
    assert_eq!(
        events[4].kind,
        EventKind::State {
            from: TodoState::Open,
            to: TodoState::Done
        }
    );
    assert_eq!(events[4].actor, ACTOR);
    assert_eq!(
        after.tags, before.tags,
        "a done todo keeps its column label"
    );
    assert_eq!(
        after.todo.as_ref().unwrap().workflow,
        before.todo.as_ref().unwrap().workflow
    );
}

#[test]
fn adding_a_stage_to_a_done_todo_reopens_it_with_one_state_event_and_no_schema_change() {
    let (_dir, s) = fixture("store-basic");
    let id = id_of(BASIC);
    ops::set_stage(&s, &id, "x0n4ke", StageStatus::Done, seen(&s, &id), ACTOR).unwrap();
    let (done, hash) = item_of(&s, &id);
    assert_eq!(done.todo.as_ref().unwrap().state, TodoState::Done);
    let log_before = events_of(&s, &id);
    let marker = read(&s, &DocPath::config());
    let head = s.plan_head().unwrap();
    let drafts = vec![
        draft("a", Some("x0n4ke"), "Done", &[]),
        draft("b", None, "Review", &[]),
    ];

    let (result, written) = docs_changed(&s, || replace(&s, &id, drafts, Expect::Hash(hash)));
    result.unwrap().unwrap();

    let (item, log) = (DocPath::item(&id), DocPath::events(&id));
    assert_eq!(written, paths(&[&item, &log]));
    assert_eq!(journal(&s, head), [item.as_str(), log.as_str()]);
    let (after, _) = item_of(&s, &id);
    assert_eq!(after.todo.as_ref().unwrap().state, TodoState::Open);
    assert_eq!(stages_of(&after)[0].status, StageStatus::Done);
    assert_eq!(after.tags, done.tags);
    let events = events_of(&s, &id);
    assert_eq!(events.len(), log_before.len() + 1);
    assert_eq!(
        events.last().unwrap().kind,
        EventKind::State {
            from: TodoState::Done,
            to: TodoState::Open
        }
    );
    assert_eq!(read(&s, &DocPath::config()), marker);
}

#[test]
fn a_new_need_raises_the_schema_in_the_same_batch_and_a_plain_stage_does_not() {
    let (_dir, s) = fixture("store-basic");
    let id = id_of(BASIC);
    let marker = DocPath::config();
    assert!(read(&s, &marker).starts_with("schema = 1\n"));

    let plain = vec![
        draft("a", Some("x0n4ke"), "Done", &[]),
        draft("b", None, "Review", &[]),
    ];
    let (result, written) = docs_changed(&s, || replace(&s, &id, plain, seen(&s, &id)));
    result.unwrap().unwrap();
    assert_eq!(written, paths(&[&DocPath::item(&id)]));
    assert!(read(&s, &marker).starts_with("schema = 1\n"));

    let head = s.plan_head().unwrap();
    let needing = vec![
        draft("a", Some("x0n4ke"), "Done", &[]),
        draft(
            "b",
            Some(&stages_of(&item_of(&s, &id).0)[1].id),
            "Review",
            &["a"],
        ),
    ];
    let (result, written) = docs_changed(&s, || replace(&s, &id, needing, seen(&s, &id)));
    result.unwrap().unwrap();
    assert_eq!(written, paths(&[&DocPath::item(&id), &marker]));
    assert_eq!(
        journal(&s, head),
        [DocPath::item(&id).as_str(), marker.as_str()]
    );
    assert!(read(&s, &marker).starts_with("schema = 2\n"));
}

// What `replace_stages` leaves is what the steps of `edit_stages` leave, up to the things
// that differ by nature: the ids of new stages (replaced by their place), the item's own time
// and the value of a stage's time. A time is only read as "touched" (it is not the one that
// `original` has) or "as stored"; the values are the clock's, which differs between two stores
// that were set up a second apart. `original` is the item as the same store held it before.
// `forgiven` names the stages whose steps touched them and left them as they were; a draft
// sees only the net result and touches none of those.
fn shape(original: &Item, item: &Item, forgiven: &BTreeSet<String>) -> Vec<u8> {
    let was = stages_of(original);
    let mut item = item.clone();
    item.updated = "2000-01-01T00:00:00Z".parse().unwrap();
    let todo = item.todo.as_mut().unwrap();
    let mut renamed = BTreeMap::new();
    for stage in &todo.stages {
        if was.iter().all(|old| old.id != stage.id) {
            renamed.insert(stage.id.clone(), format!("new{}", renamed.len() + 1));
        }
    }
    let touched: jiff::Timestamp = "2000-01-01T00:00:00Z".parse().unwrap();
    let as_stored: jiff::Timestamp = "1999-01-01T00:00:00Z".parse().unwrap();
    for stage in &mut todo.stages {
        let old = was.iter().find(|old| old.id == stage.id);
        if let Some(id) = renamed.get(&stage.id) {
            stage.id = id.clone();
        }
        for need in &mut stage.needs {
            if let Some(id) = renamed.get(need) {
                *need = id.clone();
            }
        }
        stage.needs.sort();
        stage.updated = match old {
            Some(old) if old.updated == stage.updated || forgiven.contains(&stage.id) => {
                old.updated.map(|_| as_stored)
            }
            _ => Some(touched),
        };
    }
    item.to_bytes()
}

#[derive(Debug, Clone)]
enum Step {
    Add { after: Option<usize>, name: usize },
    Rename { stage: usize, name: usize },
    SetNeeds { stage: usize, needs: Vec<usize> },
    Move { stage: usize, to: usize },
    Remove { stage: usize },
}

const NAMES: [&str; 4] = ["Alpha", "Beta", "Gamma", "Delta"];

// One step of `edit_stages`; a step that the op refuses (a cycle, the last stage) is skipped,
// as it writes nothing.
fn apply(s: &Store, id: &ItemId, step: &Step) {
    let edit = |edit: StagesEdit| {
        let _ = ops::edit_stages(s, id, edit, seen(s, id), ACTOR);
    };
    let item = item_of(s, id).0;
    let stages = stages_of(&item);
    let at = |n: usize| stages[n % stages.len()].id.clone();
    match step {
        Step::Add { after, name } => edit(StagesEdit::Add {
            name: NAMES[*name].into(),
            after: after.map(at),
        }),
        Step::Rename { stage, name } => edit(StagesEdit::Rename {
            stage: at(*stage),
            name: NAMES[*name].into(),
        }),
        Step::SetNeeds { stage, needs } => edit(StagesEdit::SetNeeds {
            stage: at(*stage),
            needs: needs.iter().map(|n| at(*n)).collect(),
        }),
        Step::Move { stage, to } => edit(StagesEdit::Move {
            stage: at(*stage),
            to: to % stages.len(),
        }),
        // Stages that need the removed one lose that need in the shared write path.
        Step::Remove { stage } => edit(StagesEdit::Remove { stage: at(*stage) }),
    }
}

fn draft_of(original: &Item, last: &Item) -> Vec<StageDraft> {
    let known: BTreeSet<_> = stages_of(original).iter().map(|s| s.id.as_str()).collect();
    stages_of(last)
        .iter()
        .map(|stage| StageDraft {
            key: stage.id.clone(),
            id: known.contains(stage.id.as_str()).then(|| stage.id.clone()),
            name: stage.name.clone(),
            needs: stage.needs.clone(),
        })
        .collect()
}

fn equivalent(steps: &[Step]) {
    let (_by_steps, s1) = fixture("store-v12");
    let (_by_draft, s2) = fixture("store-v12");
    let id = id_of(LOVELACE);
    let (original, hash) = item_of(&s2, &id);
    for step in steps {
        apply(&s1, &id, step);
    }
    let last = item_of(&s1, &id).0;
    let drafts = draft_of(&original, &last);
    replace(&s2, &id, drafts, Expect::Hash(hash))
        .unwrap_or_else(|error| panic!("the draft of {steps:?} is refused: {error}"));
    let by_draft = item_of(&s2, &id).0;

    // A draft touches no stage that the steps left alone. It does not touch one whose steps
    // came back to the start (a name set back, a need set and dropped): its name and its needs,
    // less the stages that are gone, are what they were.
    let was = stages_of(&original);
    let gone: BTreeSet<_> = was
        .iter()
        .map(|stage| stage.id.as_str())
        .filter(|id| stages_of(&last).iter().all(|stage| stage.id != *id))
        .collect();
    let mut forgiven = BTreeSet::new();
    for new in stages_of(&by_draft) {
        let Some(old) = was.iter().find(|old| old.id == new.id) else {
            continue;
        };
        let by_steps = stages_of(&last).iter().find(|s| s.id == new.id).unwrap();
        let (drafted, stepped) = (new.updated != old.updated, by_steps.updated != old.updated);
        assert!(
            !drafted || stepped,
            "the draft touched {} and the steps did not: {steps:?}",
            new.id
        );
        if stepped && !drafted {
            let mut needs: Vec<_> = old
                .needs
                .iter()
                .filter(|n| !gone.contains(n.as_str()))
                .collect();
            needs.sort();
            assert_eq!(by_steps.name, old.name, "{steps:?}");
            assert_eq!(
                by_steps.needs.iter().collect::<Vec<_>>(),
                needs,
                "{steps:?}"
            );
            forgiven.insert(new.id.clone());
        }
    }
    assert_eq!(
        shape(&original, &last, &forgiven),
        shape(&original, &by_draft, &BTreeSet::new()),
        "{steps:?}"
    );
}

#[test]
fn a_draft_gives_the_item_that_the_steps_of_edit_stages_give() {
    equivalent(&[
        Step::Add {
            after: Some(0),
            name: 0,
        },
        Step::Rename { stage: 2, name: 1 },
        Step::SetNeeds {
            stage: 3,
            needs: vec![0, 1],
        },
        Step::Move { stage: 0, to: 4 },
        Step::Remove { stage: 1 },
        Step::Add {
            after: None,
            name: 2,
        },
    ]);
    // A bare Remove of a stage that others need: s20002 (needed by s20003), s20001 (by both).
    equivalent(&[Step::Remove { stage: 1 }]);
    equivalent(&[Step::Remove { stage: 0 }]);
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (proptest::option::of(0..8usize), 0..4usize)
            .prop_map(|(after, name)| Step::Add { after, name }),
        (0..8usize, 0..4usize).prop_map(|(stage, name)| Step::Rename { stage, name }),
        (0..8usize, proptest::collection::vec(0..8usize, 0..3))
            .prop_map(|(stage, needs)| Step::SetNeeds { stage, needs }),
        (0..8usize, 0..8usize).prop_map(|(stage, to)| Step::Move { stage, to }),
        (0..8usize).prop_map(|stage| Step::Remove { stage }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 24,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn any_steps_of_edit_stages_are_one_draft(steps in proptest::collection::vec(step(), 1..8)) {
        equivalent(&steps);
    }
}

#[test]
fn a_draft_writes_the_net_state_change_where_the_steps_write_a_state_and_its_opposite() {
    let setup = || {
        let (dir, s) = fixture("store-v12");
        let id = id_of(LOVELACE);
        ops::set_stage(&s, &id, "s20002", StageStatus::Done, seen(&s, &id), ACTOR).unwrap();
        (dir, s, id)
    };

    // Remove the last unfinished stage and add another, in two writes.
    let (_by_steps, s1, id) = setup();
    let (original, _) = item_of(&s1, &id);
    let logged = events_of(&s1, &id).len();
    for edit in [
        StagesEdit::Remove {
            stage: "s20003".into(),
        },
        StagesEdit::Add {
            name: "Archive".into(),
            after: None,
        },
    ] {
        ops::edit_stages(&s1, &id, edit, seen(&s1, &id), ACTOR).unwrap();
    }
    let kinds: Vec<_> = events_of(&s1, &id)[logged..]
        .iter()
        .map(|e| e.kind.clone())
        .collect();
    assert_eq!(
        kinds,
        [
            EventKind::State {
                from: TodoState::Open,
                to: TodoState::Done
            },
            EventKind::State {
                from: TodoState::Done,
                to: TodoState::Open
            },
        ]
    );

    // The same in one write: the todo stays open and the log is not touched.
    let (_by_draft, s2, id) = setup();
    let (original_here, _) = item_of(&s2, &id);
    let drafts = vec![
        draft("a", Some("s20001"), "Request Okta PAM OPA", &[]),
        draft("b", Some("s20002"), "Provision Slurm account", &["a"]),
        draft("c", None, "Archive", &[]),
    ];
    let (result, written) = docs_changed(&s2, || replace(&s2, &id, drafts, seen(&s2, &id)));
    result.unwrap().unwrap();
    assert_eq!(written, paths(&[&DocPath::item(&id)]));
    assert_eq!(events_of(&s2, &id).len(), logged);

    let none = BTreeSet::new();
    assert_eq!(
        shape(&original, &item_of(&s1, &id).0, &none),
        shape(&original_here, &item_of(&s2, &id).0, &none)
    );
}

fn todo(title: &str) -> NewItem {
    NewItem {
        kind: Kind::Todo,
        title: title.into(),
        ..Default::default()
    }
}

fn create(s: &Store, new: NewItem) -> Result<ItemId, OpError> {
    ops::create_item(s, &Index::build(s).unwrap(), new, ACTOR).map(|(id, _)| id)
}

#[test]
fn own_stages_makes_a_todo_with_no_workflow_and_the_one_stage_done() {
    let (_dir, s) = fixture("store-v12");
    let new = NewItem {
        own_stages: true,
        ..todo("My own stages")
    };
    let (result, written) = docs_changed(&s, || create(&s, new));
    let id = result.unwrap();

    assert_eq!(
        written,
        paths(&[&DocPath::item(&id), &DocPath::events(&id)])
    );
    let raw = read(&s, &DocPath::item(&id));
    assert!(!raw.contains("workflow"), "{raw}");
    let (item, _) = item_of(&s, &id);
    let todo = item.todo.as_ref().unwrap();
    assert_eq!(todo.workflow, None);
    let stages = &todo.stages;
    assert_eq!(stages.len(), 1);
    assert_eq!(stages[0].name, "Done");
    assert_eq!(stages[0].status, StageStatus::NotStarted);
    assert!(stages[0].needs.is_empty() && stages[0].note.is_none());
    assert_eq!(todo.state, TodoState::Open);
    let log = events_of(&s, &id);
    assert!(matches!(log.as_slice(), [e] if e.kind == EventKind::Created));
}

#[test]
fn own_stages_reads_neither_the_default_workflow_nor_a_workflow_file() {
    let dir = copy("store-v12");
    let marker = dir.path().join("noted.toml");
    let text = fs::read_to_string(&marker).unwrap();
    assert!(text.contains("default_workflow = \"simple\""));
    fs::write(&marker, text.replace("\"simple\"", "\"gone\"")).unwrap();
    fs::remove_file(dir.path().join("workflows/simple.toml")).unwrap();
    let s = Store::open(dir.path()).unwrap();

    // Without the flag the store's default workflow is read, and it is not there.
    let before = files(s.dir());
    let error = create(&s, todo("From the default")).unwrap_err();
    assert!(
        matches!(&error, OpError::UnknownWorkflow(slug) if slug == "gone"),
        "{error:?}"
    );
    assert_eq!(files(s.dir()), before);

    let id = create(
        &s,
        NewItem {
            own_stages: true,
            ..todo("Own")
        },
    )
    .unwrap();
    let (item, _) = item_of(&s, &id);
    assert_eq!(item.todo.as_ref().unwrap().workflow, None);
    assert_eq!(stages_of(&item)[0].name, "Done");
    assert_eq!(
        read(&s, &DocPath::config()),
        text.replace("\"simple\"", "\"gone\"")
    );
}

#[test]
fn own_stages_with_a_workflow_is_invalid_and_writes_nothing() {
    let (_dir, s) = fixture("store-v12");
    for slug in ["simple", "onboarding", "missing"] {
        let before = files(s.dir());
        let new = NewItem {
            own_stages: true,
            workflow: Some(slug.into()),
            ..todo("Both")
        };
        let error = create(&s, new).unwrap_err();
        assert_eq!(invalid_keys(&error), ["workflow"], "{slug}");
        assert_eq!(files(s.dir()), before, "{slug}");
    }
}

#[test]
fn for_a_note_own_stages_is_ignored_as_workflow_is() {
    let (_dir, s) = fixture("store-v12");
    for (own_stages, workflow) in [(true, None), (true, Some("simple".to_owned()))] {
        let new = NewItem {
            kind: Kind::Note,
            title: "A note".into(),
            own_stages,
            workflow,
            ..Default::default()
        };
        let id = create(&s, new).unwrap();
        let (item, _) = item_of(&s, &id);
        assert_eq!(item.kind, Kind::Note);
        assert!(item.todo.is_none());
    }
}

#[test]
fn a_workflow_stays_the_origin_after_replace_stages_and_a_todo_without_one_has_none() {
    let (_dir, s) = fixture("store-v12");
    let plain = create(&s, todo("Default workflow")).unwrap();
    let named = create(
        &s,
        NewItem {
            workflow: Some("simple".into()),
            ..todo("Named workflow")
        },
    )
    .unwrap();
    let own = create(
        &s,
        NewItem {
            own_stages: true,
            ..todo("Own")
        },
    )
    .unwrap();

    for (id, workflow) in [
        (plain, Some("simple")),
        (named, Some("simple")),
        (own, None),
    ] {
        let (item, hash) = item_of(&s, &id);
        assert_eq!(item.todo.as_ref().unwrap().workflow.as_deref(), workflow);
        let mut drafts = current(&item);
        drafts[0].name = "Write".into();
        drafts.push(draft("more", None, "Review", &[]));
        replace(&s, &id, drafts, Expect::Hash(hash))
            .unwrap()
            .unwrap();

        let (after, _) = item_of(&s, &id);
        assert_eq!(stages_of(&after).len(), 2);
        assert_eq!(after.todo.as_ref().unwrap().workflow.as_deref(), workflow);
        let raw = read(&s, &DocPath::item(&id));
        assert_eq!(raw.contains("\nworkflow = "), workflow.is_some(), "{raw}");
    }
}
