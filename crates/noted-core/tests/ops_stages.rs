//! Stage and workflow edits through the public, version-checked store operations.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use noted_core::limits::{MAX_DOC_BYTES, MAX_STAGE_NEEDS};
use noted_core::ops::{self, OpError, StageKey, StagesEdit, WorkflowEdit};
use noted_core::{
    Change, DocPath, Expect, Hash, Item, ItemId, Stage, StageStatus, Store, StoreError,
};
use tempfile::TempDir;

const ACTOR: &str = "stage-test";
const BASIC: &str = "01M9FFQXW3BXVFA0N05TY65W3N";
const RANKED: &str = "01M8RQKSEG0000000000000002";
const DAMAGED: &str = "01M8RQKVD00000000000000004";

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

fn refused(s: &Store, op: impl FnOnce() -> Result<Change, OpError>) -> OpError {
    let before = files(s.dir());
    let error = op().unwrap_err();
    assert_eq!(files(s.dir()), before, "refusal wrote files: {error}");
    error
}

fn stale(error: OpError, path: DocPath, current: Option<Hash>) {
    assert!(
        matches!(error, OpError::Store(StoreError::Stale { path: p, current: h }) if p == path && h == current)
    );
}

fn seen(s: &Store, id: &ItemId) -> Expect {
    Expect::Hash(ops::load_item(s, id).unwrap().1)
}

fn needs(stage: &str, ids: &[&str]) -> StagesEdit {
    StagesEdit::SetNeeds {
        stage: stage.into(),
        needs: ids.iter().map(|s| (*s).into()).collect(),
    }
}

fn read(s: &Store, path: &DocPath) -> String {
    String::from_utf8(s.read(path).unwrap().unwrap().0).unwrap()
}

#[test]
fn first_multiline_resource_note_commits_exact_item_and_marker() {
    let (_dir, s) = fixture("store-basic");
    let id = BASIC.parse().unwrap();
    let path = DocPath::item(&id);
    let marker = DocPath::config();
    let item = read(&s, &path);
    let schema_one = read(&s, &marker);
    assert!(schema_one.starts_with("schema = 1\n"));
    let before = files(s.dir());
    let head = s.plan_head().unwrap();
    let change = ops::set_resource_note(
        &s,
        &id,
        "u7b3fa",
        Some("Read *this*.\nThen check.\r\n".into()),
        seen(&s, &id),
        ACTOR,
    )
    .unwrap();
    let updated = ops::load_item(&s, &id).unwrap().0.updated;
    let expected = item.replace("updated = \"2026-12-10T08:07:30Z\"", &format!("updated = \"{updated}\""))
        .replace("title = \"Accounting and resource limits\"\n", "title = \"Accounting and resource limits\"\nnote = \"\"\"\nRead *this*.\nThen check.\"\"\"\n");
    let raised = schema_one.replacen("schema = 1", "schema = 2", 1);
    let mut expected_files = before;
    expected_files.insert(path.as_str().into(), expected.clone().into_bytes());
    expected_files.insert(marker.as_str().into(), raised.clone().into_bytes());
    let mut actual = files(s.dir());
    // Journal records the item first: a standalone item write at schema 1 would fail.
    let journal = Path::new(".noted/changes.jsonl");
    assert!(
        actual
            .remove(journal)
            .unwrap()
            .starts_with(&expected_files.remove(journal).unwrap())
    );
    assert_eq!(actual, expected_files);
    let changes = s.changes_since(head, 3).unwrap().changes;
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0], change);
    for (n, (p, bytes)) in [(path, expected), (marker, raised)].into_iter().enumerate() {
        assert_eq!(
            (
                changes[n].seq,
                &changes[n].path,
                changes[n].hash,
                changes[n].actor.as_str()
            ),
            (
                head + 1 + n as u64,
                &p,
                Some(Hash::of(bytes.as_bytes())),
                ACTOR
            )
        );
    }
}

#[test]
fn stage_and_resource_notes_have_the_canonical_markdown_spellings() {
    for resource in [false, true] {
        let (_dir, s) = fixture("store-basic");
        let id = BASIC.parse().unwrap();
        for (input, value, encoded) in [
            ("  one line  \r\n\n", "  one line  ", "\"  one line  \""),
            ("lab\\one", "lab\\one", "'lab\\one'"),
            (
                "*one*\n\n two  \n",
                "*one*\n\n two  ",
                "\"\"\"\n*one*\n\n two  \"\"\"",
            ),
            ("one\nlab\\two\n", "one\nlab\\two", "'''\none\nlab\\two'''"),
            (
                "one\r\n+++\r\ntwo\n",
                "one\r\n+++\r\ntwo",
                "\"one\\r\\n+++\\r\\ntwo\"",
            ),
            ("  \n\t\r\n", "", ""),
        ] {
            let expect = seen(&s, &id);
            let note = Some(input.into());
            if resource {
                ops::set_resource_note(&s, &id, "u7b3fa", note, expect, ACTOR)
            } else {
                ops::edit_stages(
                    &s,
                    &id,
                    StagesEdit::SetNote {
                        stage: "x0n4ke".into(),
                        note,
                    },
                    expect,
                    ACTOR,
                )
            }
            .unwrap();
            let raw = read(&s, &DocPath::item(&id));
            let item = Item::parse(raw.as_bytes()).unwrap();
            let note = if resource {
                item.resources[0].note.as_deref()
            } else {
                item.todo.as_ref().unwrap().stages[0].note.as_deref()
            };
            assert_eq!(note, (!value.is_empty()).then_some(value));
            if value.is_empty() {
                assert!(!raw.contains("\nnote = "));
            } else {
                assert!(raw.contains(&format!("\nnote = {encoded}\n")), "{raw}");
            }
            if !value.contains('\n') && !value.is_empty() {
                assert_eq!(s.config().unwrap().schema, 1);
            }
        }
    }
}

#[test]
fn waiting_status_refuses_each_transition_by_name_and_allows_reset() {
    let (_dir, s) = fixture("store-v12");
    let id = DAMAGED.parse().unwrap();
    let (before, hash) = ops::load_item(&s, &id).unwrap();
    let t = before.todo.as_ref().unwrap();
    let stage = t.next_stage().unwrap(); // advance's fallback when every unfinished stage waits
    assert_eq!(stage.id, "s40002");
    let error = refused(&s, || {
        ops::set_stage(
            &s,
            &id,
            &stage.id,
            StageStatus::Done,
            Expect::Hash(hash),
            ACTOR,
        )
    });
    assert!(
        matches!(error, OpError::Waiting { stage, waits_for } if stage == "Reinstall" && waits_for == ["Test"])
    );
    ops::set_stage(
        &s,
        &id,
        "s40002",
        StageStatus::NotStarted,
        Expect::Hash(hash),
        ACTOR,
    )
    .unwrap();
    let (after, hash) = ops::load_item(&s, &id).unwrap();
    let reset = after.todo.as_ref().unwrap();
    assert_eq!(after.tags, before.tags);
    assert_eq!(
        (&reset.rank, reset.state, &reset.workflow),
        (&t.rank, t.state, &t.workflow)
    );
    assert_eq!(reset.stages[0], t.stages[0]);
    assert_eq!(reset.stages[2], t.stages[2]);
    assert_eq!(reset.stages[1].needs, t.stages[1].needs);
    assert_eq!(reset.stages[1].status, StageStatus::NotStarted);
    for status in [
        StageStatus::InProgress,
        StageStatus::Blocked,
        StageStatus::Done,
        StageStatus::Skipped,
    ] {
        let error = refused(&s, || {
            ops::set_stage(&s, &id, "s40002", status, Expect::Hash(hash), ACTOR)
        });
        assert!(
            matches!(error, OpError::Waiting { stage, waits_for } if stage == "Reinstall" && waits_for == ["Test"])
        );
    }
}

#[test]
fn needs_repair_only_the_selected_row_and_reject_new_damage() {
    let (_dir, s) = fixture("store-v12");
    let id = DAMAGED.parse().unwrap();
    let edit = |e| ops::edit_stages(&s, &id, e, seen(&s, &id), ACTOR);
    for bad in ["absent", "s40001"] {
        let error = refused(&s, || edit(needs("s40001", &["zzzzzz", bad])));
        assert!(matches!(error, OpError::Invalid(p) if p[0].key == "todo.stages[s40001].needs"));
    }
    let original = ops::load_item(&s, &id).unwrap().0.todo.unwrap();
    edit(needs("s40001", &["zzzzzz", "s40003", "s40002", "s40003"])).unwrap();
    let repaired = ops::load_item(&s, &id).unwrap().0.todo.unwrap();
    assert_eq!(repaired.stages[0].needs, ["s40002", "s40003"]);
    assert_eq!(repaired.stages[1..], original.stages[1..]);
    let error = refused(&s, || edit(needs("s40002", &["s40001", "s40003"])));
    assert!(
        matches!(error, OpError::StageCycle { stages } if stages == ["Reinstall", "Drain", "Reinstall"])
    );
    edit(StagesEdit::Remove {
        stage: "s40003".into(),
    })
    .unwrap();
    let t = ops::load_item(&s, &id).unwrap().0.todo.unwrap();
    assert_eq!(t.stages.len(), 2);
    assert_eq!(t.stages[0].needs, ["s40002"]);
    assert!(t.stages[1].needs.is_empty());
}

#[test]
fn need_limit_counts_distinct_ids_and_allows_repairs_above_limit() {
    let (_dir, s) = fixture("store-v12");
    let id = RANKED.parse().unwrap();
    let mut item = ops::load_item(&s, &id).unwrap().0;
    let t = item.todo.as_mut().unwrap();
    let ids: Vec<_> = (0..MAX_STAGE_NEEDS + 3)
        .map(|i| format!("x{i:05}"))
        .collect();
    for id in &ids {
        let mut stage = Stage::new("step");
        stage.id.clone_from(id);
        t.stages.push(stage);
    }
    t.stages[0].needs = ids[..MAX_STAGE_NEEDS + 2].to_vec();
    fs::write(s.dir().join(DocPath::item(&id).as_str()), item.to_bytes()).unwrap();
    s.reconcile().unwrap();
    let set = |needs| {
        ops::edit_stages(
            &s,
            &id,
            StagesEdit::SetNeeds {
                stage: "s20001".into(),
                needs,
            },
            seen(&s, &id),
            ACTOR,
        )
    };
    let check_limit = |error| {
        assert!(matches!(error, OpError::Invalid(p) if p[0].key == "todo.stages[s20001].needs"))
    };
    check_limit(refused(&s, || set(ids.clone())));
    set(ids[..MAX_STAGE_NEEDS + 1].to_vec()).unwrap();
    let mut repeated = ids[..MAX_STAGE_NEEDS].to_vec();
    repeated.extend_from_within(..);
    repeated.reverse();
    set(repeated).unwrap();
    assert_eq!(
        ops::load_item(&s, &id).unwrap().0.todo.unwrap().stages[0].needs,
        ids[..MAX_STAGE_NEEDS]
    );
    check_limit(refused(&s, || set(ids[..MAX_STAGE_NEEDS + 1].to_vec())));
}

#[test]
fn missing_item_stage_or_resource_never_retargets_an_edit() {
    let (_dir, s) = fixture("store-basic");
    let id = BASIC.parse().unwrap();
    let old = seen(&s, &id);
    ops::set_resource_note(&s, &id, "u7b3fa", Some("change".into()), old, ACTOR).unwrap();
    let hash = ops::load_item(&s, &id).unwrap().1;
    let stage = |expect| ops::edit_stages(&s, &id, needs("absent", &[]), expect, ACTOR);
    let resource = |expect| ops::set_resource_note(&s, &id, "absent", None, expect, ACTOR);
    for op in [&stage as &dyn Fn(Expect) -> _, &resource] {
        stale(refused(&s, || op(old)), DocPath::item(&id), Some(hash));
    }
    assert!(
        matches!(refused(&s, || stage(Expect::Hash(hash))), OpError::UnknownStage {item, stage} if item == id && stage == "absent")
    );
    assert!(
        matches!(refused(&s, || resource(Expect::Hash(hash))), OpError::UnknownResource {item, resource} if item == id && resource == "absent")
    );
    let absent = ItemId::from_parts(0, 1);
    stale(
        refused(&s, || {
            ops::set_resource_note(&s, &absent, "u7b3fa", None, old, ACTOR)
        }),
        DocPath::item(&absent),
        None,
    );
}

const TEMPLATE: &str = "new-user-account";

fn template(s: &Store) -> (noted_core::Workflow, Hash) {
    ops::load_workflow(s, TEMPLATE).unwrap().unwrap()
}

fn check_oversized_workflow(
    s: &Store,
    shown: Hash,
    op: impl Fn(Expect) -> Result<Change, OpError>,
) {
    let path = DocPath::workflow(TEMPLATE).unwrap();
    let file = s.dir().join(path.as_str());
    let mut peer = fs::read(&file).unwrap();
    peer.resize(MAX_DOC_BYTES as usize + 2, b' ');
    let mut previous = shown;
    // The second peer edit changes only the byte beyond the bounded read.
    for &tail in b" \n" {
        *peer.last_mut().unwrap() = tail;
        fs::write(&file, &peer).unwrap();
        let current = Hash::of(&peer);
        for expect in [Expect::Hash(previous), Expect::Absent] {
            stale(refused(s, || op(expect)), path.clone(), Some(current));
        }
        for expect in [Expect::Hash(current), Expect::Any] {
            assert!(matches!(
                refused(s, || op(expect)),
                OpError::Store(StoreError::TooLarge {
                    limit: MAX_DOC_BYTES
                })
            ));
        }
        previous = current;
    }
}

#[test]
fn workflow_stage_edit_checks_the_oversized_replacement() {
    let (_dir, s) = fixture("store-basic");
    let (_, shown) = template(&s);
    check_oversized_workflow(&s, shown, |expect| {
        let edit = WorkflowEdit::Describe {
            stage: StageKey::Row(0),
            description: Some("typed description".into()),
        };
        ops::edit_workflow(&s, TEMPLATE, edit, expect, ACTOR)
    });
}

#[test]
fn workflow_save_checks_the_oversized_replacement_after_loading_the_draft() {
    let (_dir, s) = fixture("store-basic");
    let (mut draft, shown) = template(&s);
    draft.stages[0].description = Some("typed description".into());
    check_oversized_workflow(&s, shown, |expect| {
        ops::save_workflow(&s, TEMPLATE, &draft, expect, ACTOR)
    });
}

#[test]
fn workflow_first_needs_assign_stable_ids_and_keep_instantiated_todos() {
    use StageKey::{Id, Row};
    let (_dir, s) = fixture("store-basic");
    let items = s.dir().join("items");
    let originals = files(&items);
    let apply =
        |edit| ops::edit_workflow(&s, TEMPLATE, edit, Expect::Hash(template(&s).1), ACTOR).unwrap();
    let md = "  *guide*  \n\n```sh\nrun\n```\n";
    apply(WorkflowEdit::Describe {
        stage: Row(1),
        description: Some(md.into()),
    });
    apply(WorkflowEdit::Add {
        name: "finish".into(),
        after: None,
    });
    assert_eq!(s.config().unwrap().schema, 1);
    assert!(template(&s).0.stages.iter().all(|s| s.id.is_none()));

    let head = s.plan_head().unwrap();
    apply(WorkflowEdit::SetNeeds {
        stage: Row(1),
        needs: vec![Row(3), Row(0)],
    });
    let (w, _) = template(&s);
    let ids: Vec<_> = w.stages.iter().map(|s| s.id.clone().unwrap()).collect();
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
    assert!(ids.iter().all(|id| noted_core::id::is_short_id(id)));
    let mut expected_needs = [ids[3].clone(), ids[0].clone()];
    expected_needs.sort();
    assert_eq!(w.stages[1].needs, expected_needs);
    assert_eq!(w.stages[1].description.as_deref(), Some(md));
    assert_eq!(s.config().unwrap().schema, 2);
    let changed: Vec<_> = s
        .changes_since(head, 3)
        .unwrap()
        .changes
        .into_iter()
        .map(|c| c.path)
        .collect();
    assert_eq!(
        changed,
        [DocPath::workflow(TEMPLATE).unwrap(), DocPath::config()]
    );

    let key = |i: usize| Id(ids[i].clone());
    apply(WorkflowEdit::Move {
        stage: key(1),
        to: 0,
    });
    apply(WorkflowEdit::Rename {
        stage: key(1),
        name: "provision".into(),
    });
    apply(WorkflowEdit::Add {
        name: "review".into(),
        after: Some(key(1)),
    });
    apply(WorkflowEdit::Remove { stage: key(3) });
    let w = template(&s).0;
    assert_eq!(w.stages[0].id.as_ref(), Some(&ids[1]));
    assert_eq!(w.stages[0].name, "provision");
    assert_eq!(w.stages[0].description.as_deref(), Some(md));
    assert_eq!(w.stages[0].needs, [ids[0].clone()]);
    assert_eq!(w.stages[1].name, "review");
    assert!(!ids.contains(w.stages[1].id.as_ref().unwrap()));
    assert_eq!(w.stages[2].id.as_ref(), Some(&ids[0]));
    assert_eq!(files(&items), originals);
    // A new todo gets its own mapped graph and Markdown, unlike the old instances.
    let (new, _) = ops::create_item(
        &s,
        &noted_core::Index::build(&s).unwrap(),
        ops::NewItem {
            kind: noted_core::Kind::Todo,
            title: "new instance".into(),
            workflow: Some(TEMPLATE.into()),
            ..Default::default()
        },
        ACTOR,
    )
    .unwrap();
    let t = ops::load_item(&s, &new).unwrap().0.todo.unwrap();
    assert_eq!(t.stages[0].note.as_deref(), Some(md.trim_end_matches('\n')));
    assert_eq!(t.stages[0].needs, [t.stages[2].id.clone()]);
    assert_ne!(t.stages[2].id, ids[0]);
}

#[test]
fn workflow_keys_use_the_observed_version_and_missing_targets_are_stale() {
    use StageKey::{Id, Row};
    let (_dir, s) = fixture("store-basic");
    let path = DocPath::workflow(TEMPLATE).unwrap();
    let edit = |edit, expect| ops::edit_workflow(&s, TEMPLATE, edit, expect, ACTOR);
    let describe = |stage| WorkflowEdit::Describe {
        stage,
        description: Some("typed".into()),
    };
    let (_, observed) = template(&s);
    edit(
        WorkflowEdit::Move {
            stage: Row(3),
            to: 1,
        },
        Expect::Hash(observed),
    )
    .unwrap();
    let (_, moved) = template(&s);
    stale(
        refused(&s, || edit(describe(Row(1)), Expect::Hash(observed))),
        path.clone(),
        Some(moved),
    );
    stale(
        refused(&s, || edit(describe(Row(1)), Expect::Absent)),
        path.clone(),
        Some(moved),
    );
    for key in [Row(99), Id("gone".into())] {
        stale(
            refused(&s, || {
                edit(
                    WorkflowEdit::SetNeeds {
                        stage: Row(1),
                        needs: vec![key.clone()],
                    },
                    Expect::Hash(moved),
                )
            }),
            path.clone(),
            Some(moved),
        );
        stale(
            refused(&s, || edit(describe(key), Expect::Hash(moved))),
            path.clone(),
            Some(moved),
        );
    }
    edit(
        WorkflowEdit::SetNeeds {
            stage: Row(0),
            needs: vec![],
        },
        Expect::Hash(moved),
    )
    .unwrap();
    let (w, hash) = template(&s);
    let key = Id(w.stages[1].id.clone().unwrap());
    edit(
        WorkflowEdit::Remove { stage: key.clone() },
        Expect::Hash(hash),
    )
    .unwrap();
    let current = template(&s).1;
    stale(
        refused(&s, || edit(describe(key), Expect::Hash(current))),
        path.clone(),
        Some(current),
    );
    fs::remove_file(s.dir().join(path.as_str())).unwrap();
    s.reconcile().unwrap();
    stale(
        refused(&s, || edit(describe(Row(0)), Expect::Hash(current))),
        path,
        None,
    );
    assert!(
        matches!(refused(&s, || edit(describe(Row(0)), Expect::Absent)), OpError::UnknownWorkflow(slug) if slug == TEMPLATE)
    );
}

#[test]
fn workflow_set_needs_reports_missing_keys_before_duplicates() {
    use StageKey::{Id, Row};
    let (_dir, s) = fixture("store-basic");
    let (mut workflow, original) = template(&s);
    workflow.stages.truncate(2);
    ops::save_workflow(&s, TEMPLATE, &workflow, Expect::Hash(original), ACTOR).unwrap();
    let path = DocPath::workflow(TEMPLATE).unwrap();
    let (_, hash) = template(&s);
    assert_eq!(s.config().unwrap().schema, 1);

    for missing in [Row(999), Id("gone".into())] {
        for needs in [
            vec![Row(1), Row(1), missing.clone()],
            vec![missing.clone(), Row(1), Row(1)],
        ] {
            let edit = WorkflowEdit::SetNeeds {
                stage: Row(0),
                needs,
            };
            let error = refused(&s, || {
                ops::edit_workflow(&s, TEMPLATE, edit, Expect::Hash(hash), ACTOR)
            });
            stale(error, path.clone(), Some(hash));
        }
    }
}

#[test]
fn workflow_rejects_invalid_template_edits_before_promotion() {
    use StageKey::Row;
    let (_dir, s) = fixture("store-basic");
    let (mut workflow, hash) = template(&s);
    // A partially identified template keeps its supplied ids on the first needs edit.
    workflow.stages[2].id = Some("existing".into());
    for i in 0..MAX_STAGE_NEEDS {
        let mut extra = workflow.stages[0].clone();
        extra.name = format!("stage {i}");
        workflow.stages.push(extra);
    }
    let set = |needs| WorkflowEdit::SetNeeds {
        stage: Row(0),
        needs,
    };
    let error = refused(&s, || {
        ops::edit_workflow(&s, TEMPLATE, set(vec![Row(0)]), Expect::Hash(hash), ACTOR)
    });
    assert!(matches!(error, OpError::Invalid(_)));
    assert_eq!(s.config().unwrap().schema, 1);
    ops::save_workflow(&s, TEMPLATE, &workflow, Expect::Hash(hash), ACTOR).unwrap();
    let edit = |e| ops::edit_workflow(&s, TEMPLATE, e, Expect::Hash(template(&s).1), ACTOR);
    for needs in [
        vec![Row(0)],
        vec![Row(2), StageKey::Id("existing".into())],
        (1..=MAX_STAGE_NEEDS + 1).map(Row).collect(),
    ] {
        assert!(matches!(
            refused(&s, || edit(set(needs))),
            OpError::Invalid(_)
        ));
    }
    edit(set(vec![Row(2)])).unwrap();
    let w = template(&s).0;
    assert_eq!(w.stages[2].id.as_deref(), Some("existing"));
    assert_eq!(w.stages[0].needs, ["existing"]);
    assert!(matches!(
        refused(&s, || edit(WorkflowEdit::SetNeeds {
            stage: StageKey::Id("existing".into()),
            needs: vec![Row(0)]
        })),
        OpError::Invalid(_)
    ));
    assert!(matches!(
        refused(&s, || edit(WorkflowEdit::Rename {
            stage: Row(0),
            name: " ".into()
        })),
        OpError::Invalid(_)
    ));
    let simple = ops::load_workflow(&s, "simple").unwrap().unwrap().1;
    assert!(matches!(
        refused(&s, || ops::edit_workflow(
            &s,
            "simple",
            WorkflowEdit::Remove { stage: Row(0) },
            Expect::Hash(simple),
            ACTOR
        )),
        OpError::LastStage
    ));
}
