use super::*;
use crate::config::{MIN_SCHEMA, StoreConfig};
use crate::store::{parse_config, required_schema};

fn marker(store: &Store) -> Result<(Vec<u8>, Hash), StoreError> {
    store
        .read(&DocPath::config())?
        .ok_or_else(|| StoreError::NotAStore(store.dir().into()))
}

/// Reads the configuration and the hash of the very same bytes.
pub fn load_config(store: &Store) -> Result<(StoreConfig, Hash), OpError> {
    let (bytes, hash) = marker(store)?;
    Ok((parse_config(&bytes)?, hash))
}

// Change only the value, retaining comments, BOM, and empty user-written tables. A marker that
// already states `target` or more is left alone: the schema never goes down.
fn raised(bytes: &[u8], target: u32) -> Result<Option<Vec<u8>>, StoreError> {
    if parse_config(bytes)?.schema >= target {
        return Ok(None);
    }
    #[derive(serde::Deserialize)]
    struct Header {
        schema: toml::Spanned<u32>,
    }
    let invalid = |reason: String| StoreError::Invalid {
        path: DocPath::config(),
        reason,
    };
    let text = crate::workflow::utf8_text(bytes).map_err(|e| invalid(e.to_string()))?;
    let header: Header = toml::from_str(text).map_err(|e| invalid(e.to_string()))?;
    let offset = bytes.len() - text.len();
    let span = header.schema.span();
    let mut out = bytes.to_vec();
    out.splice(
        offset + span.start..offset + span.end,
        target.to_string().bytes(),
    );
    Ok(Some(out))
}

pub(super) fn raise(
    store: &Store,
    docs: &mut Vec<BatchDoc>,
    observed: Option<&[u8]>,
) -> Result<(), OpError> {
    plan_raise(store, docs, observed)?;
    if let Some(doc) = docs
        .iter()
        .find(|d| d.path.kind() == crate::DocKind::Config)
        && let BatchAction::Write(bytes) = &doc.action
    {
        use crate::limits::{MAX_BOARD_COLUMNS, MAX_LABELS};
        let config = parse_config(bytes)?;
        let (key, limit, what) = if config.labels.len() > MAX_LABELS {
            ("labels", MAX_LABELS, "label definitions")
        } else if config.board.columns.len() > MAX_BOARD_COLUMNS {
            ("board.columns", MAX_BOARD_COLUMNS, "board columns")
        } else {
            return Ok(());
        };
        // A byte-identical write still checks its version and returns its Change,
        // but it does not install a new marker. Only hash here on the refusal path.
        if doc.expected != Some(Hash::of(bytes)) {
            return Err(invalid(key, format!("at most {limit} {what} are allowed")));
        }
    }
    Ok(())
}

fn plan_raise(
    store: &Store,
    docs: &mut Vec<BatchDoc>,
    observed: Option<&[u8]>,
) -> Result<(), StoreError> {
    let level = docs
        .iter()
        .map(|doc| match &doc.action {
            BatchAction::Write(bytes) => required_schema(&doc.path, bytes),
            _ => MIN_SCHEMA,
        })
        .max()
        .unwrap_or(MIN_SCHEMA);
    if level <= MIN_SCHEMA {
        return Ok(());
    }
    let path = DocPath::config();
    if let Some(doc) = docs.iter_mut().find(|d| d.path == path) {
        let bytes = match &doc.action {
            BatchAction::Write(bytes) => bytes,
            BatchAction::Check => {
                observed.ok_or_else(|| std::io::Error::other("missing checked marker bytes"))?
            }
            BatchAction::Delete => return Ok(()), // store validator refuses marker deletion
        };
        if let Some(bytes) = raised(bytes, level)? {
            doc.action = BatchAction::Write(bytes);
        }
    } else {
        let loaded;
        let (bytes, hash) = match observed {
            Some(bytes) => (bytes, Hash::of(bytes)),
            None => {
                loaded = marker(store)?;
                (loaded.0.as_slice(), loaded.1)
            }
        };
        if let Some(bytes) = raised(bytes, level)? {
            docs.push(BatchDoc {
                path,
                expected: Some(hash),
                action: BatchAction::Write(bytes),
            });
        }
    }
    Ok(())
}

/// Raises a store whose documents require a newer schema, to the highest level any doc needs.
pub fn raise_schema(store: &Store, actor: &str) -> Result<Option<Change>, OpError> {
    let path = DocPath::config();
    'plan: for _ in 0..crate::limits::MAX_PLAN_ATTEMPTS {
        let head = store.plan_head()?;
        let (bytes, hash) = marker(store)?;
        let inconsistent = store.inconsistent_levels()?;
        let level = inconsistent
            .iter()
            .map(|(_, _, needs)| *needs)
            .max()
            .unwrap_or(MIN_SCHEMA);
        let mut config = dependency(path.clone(), hash);
        if !inconsistent.is_empty()
            && let Some(bytes) = raised(&bytes, level)?
        {
            config.action = BatchAction::Write(bytes);
        }
        let mut docs = vec![config];
        for (p, h, _) in inconsistent {
            if p != path {
                docs.push(dependency(p, h));
            } else if h != hash {
                continue 'plan;
            }
        }
        match commit(store, Some(head), docs, None, actor) {
            Ok(Some(mut changes)) => return Ok(changes.pop()),
            Ok(None) | Err(OpError::Store(StoreError::Stale { .. })) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(StoreError::Stale {
        current: store.read(&path)?.map(|d| d.1),
        path,
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::{MAX_BOARD_COLUMNS, MAX_LABELS};

    fn copied_store() -> (tempfile::TempDir, Store) {
        use std::{fs, path::Path};
        fn copy(src: &Path, dst: &Path) {
            for entry in fs::read_dir(src).unwrap() {
                let entry = entry.unwrap();
                let dest = dst.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    fs::create_dir(&dest).unwrap();
                    copy(&entry.path(), &dest);
                } else {
                    fs::copy(entry.path(), dest).unwrap();
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        copy(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12"),
            dir.path(),
        );
        let store = Store::open(dir.path()).unwrap();
        (dir, store)
    }

    fn at_limits(store: &Store) -> StoreConfig {
        let mut config = store.config().unwrap();
        config.labels = (0..MAX_LABELS)
            .map(|i| (format!("label{i}"), Default::default()))
            .collect();
        config.board.columns = (0..MAX_BOARD_COLUMNS)
            .map(|i| format!("label{i}"))
            .collect();
        config
    }

    #[test]
    fn doctor_replans_an_over_limit_raise_after_unjournaled_repair() {
        let (_dir, store) = copied_store();
        let path = DocPath::config();
        let file = store.dir().join(path.as_str());
        let mut config = at_limits(&store);
        config.schema = crate::config::MIN_SCHEMA;
        let repaired = config.to_bytes();
        config.board.columns.push("extra".into());
        std::fs::write(&file, config.to_bytes()).unwrap();
        let before = store.preview_snapshot().unwrap();
        super::super::tests::interleave(move || std::fs::write(file, repaired).unwrap());
        let change = raise_schema(&store, "doctor").unwrap().unwrap();
        assert_eq!(change.path, path);
        config.board.columns.pop();
        config.schema = 2;
        let mut expected = before.docs;
        expected.insert(path, Hash::of(&config.to_bytes()));
        assert_eq!(store.preview_snapshot().unwrap().docs, expected);
        // The only journal entries are the observed hand repair and its promotion.
        assert_eq!(change.seq, before.head + 2);
        assert_eq!(store.plan_head().unwrap(), change.seq);
    }

    #[test]
    fn invalid_marker_plan_checks_other_paths_before_the_head() {
        let (_dir, store) = copied_store();
        let path = DocPath::config();
        let mut config = at_limits(&store);
        config.labels.insert("extra".into(), Default::default());
        let (_, hash) = marker(&store).unwrap();
        let doc = write_doc(path, Some(hash), config.to_bytes()).unwrap();
        let other = DocPath::workflow("new").unwrap();
        let proposal = write_doc(
            other.clone(),
            None,
            b"name='new'\n[[stages]]\nname='stage'\n".to_vec(),
        )
        .unwrap();
        let head = store.plan_head().unwrap();
        let log = DocPath::events(&ItemId::generate());
        store
            .write(&log, b"other", Expect::Absent, "other")
            .unwrap();
        let plan = || {
            commit(
                &store,
                Some(head),
                vec![doc.clone(), proposal.clone()],
                None,
                "test",
            )
        };
        let before = store.preview_snapshot().unwrap();
        assert_eq!(plan().unwrap(), None);
        assert_eq!(store.preview_snapshot().unwrap(), before);
        std::fs::write(store.dir().join(other.as_str()), b"hand edit").unwrap();
        let before = store.preview_snapshot().unwrap();
        assert!(
            matches!(plan(),Err(OpError::Store(StoreError::Stale {path,current})) if path==other && current==Some(Hash::of(b"hand edit")))
        );
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }

    #[test]
    fn identical_over_limit_marker_returns_its_change_but_comment_rewrite_refuses() {
        let (_dir, store) = copied_store();
        let path = DocPath::config();
        let mut config = at_limits(&store);
        config.board.columns.push("extra".into());
        let bytes = config.to_bytes();
        let prior = store.write(&path, &bytes, Expect::Any, "other").unwrap();
        let write = |b: Vec<u8>| {
            commit(
                &store,
                None,
                vec![write_doc(path.clone(), prior.hash, b).unwrap()],
                None,
                "test",
            )
        };
        let before = store.preview_snapshot().unwrap();
        assert_eq!(
            write(bytes.clone()).unwrap().unwrap(),
            std::slice::from_ref(&prior)
        );
        let commented = [bytes.as_slice(), b"# comment\n"].concat();
        assert!(
            matches!(write(commented.clone()),Err(OpError::Invalid(p)) if p[0].key=="board.columns")
        );
        assert_eq!(store.preview_snapshot().unwrap(), before);
        std::fs::write(store.dir().join(path.as_str()), &commented).unwrap();
        let before = store.preview_snapshot().unwrap();
        assert!(
            matches!(write(bytes),Err(OpError::Store(StoreError::Stale {path:p,current})) if p==path && current==Some(Hash::of(&commented)))
        );
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }

    #[test]
    fn item_workflow_and_doctor_promotions_refuse_over_limit_markers_atomically() {
        let (_dir, store) = copied_store();
        let path = DocPath::config();
        let id = "01M8RQKSEG0000000000000002".parse().unwrap();
        let (mut item, hash) = load_item(&store, &id).unwrap();
        item.tags.push("extra".into());
        let (workflow, _) = load_workflow(&store, "onboarding").unwrap().unwrap();
        for key in ["labels", "board.columns"] {
            let mut config = at_limits(&store);
            config.schema = crate::config::MIN_SCHEMA;
            if key == "labels" {
                config.labels.insert("extra".into(), Default::default());
            } else {
                config.board.columns.push("extra".into());
            }
            let bytes = config.to_bytes();
            std::fs::write(store.dir().join(path.as_str()), &bytes).unwrap();
            let before = store.preview_snapshot().unwrap();
            let checked_marker = dependency(path.clone(), Hash::of(&bytes));
            let proposed_workflow = write_doc(
                DocPath::workflow("copy").unwrap(),
                None,
                workflow.to_bytes(),
            )
            .unwrap();
            for error in [
                update_item(
                    &store,
                    &id,
                    ItemPatch {
                        tags: Some(item.tags.clone()),
                        ..Default::default()
                    },
                    Expect::Hash(hash),
                    "test",
                )
                .unwrap_err(),
                save_edited_item(&store, &id, &item.to_bytes(), hash, "test").unwrap_err(),
                save_workflow(&store, "copy", &workflow, Expect::Absent, "test").unwrap_err(),
                raise_schema(&store, "test").unwrap_err(),
                commit(
                    &store,
                    None,
                    vec![checked_marker, proposed_workflow],
                    Some(&bytes),
                    "test",
                )
                .unwrap_err(),
            ] {
                assert!(
                    matches!(error,OpError::Invalid(problems) if problems.len()==1 && problems[0].key==key)
                );
            }
            assert_eq!(store.preview_snapshot().unwrap(), before);
        }
    }

    #[test]
    fn marker_checks_tolerate_excess_but_explicit_writes_must_repair_it() {
        let (_dir, store) = copied_store();
        let path = DocPath::config();
        let bounded = at_limits(&store);
        let mut excess = bounded.clone();
        excess.labels.insert("extra".into(), Default::default());
        excess.board.columns.push("extra".into());
        let bytes = excess.to_bytes();
        let hash = Hash::of(&bytes);
        store.write(&path, &bytes, Expect::Any, "transfer").unwrap();
        let id = "01M8RQKSEG0000000000000002".parse().unwrap();
        let mut expected = store.preview_snapshot().unwrap();
        let change = update_item(
            &store,
            &id,
            ItemPatch {
                title: Some("new title".into()),
                ..Default::default()
            },
            Expect::Hash(expected.docs[&DocPath::item(&id)]),
            "test",
        )
        .unwrap();
        expected.docs.insert(change.path, change.hash.unwrap());
        expected.head += 1;
        commit(
            &store,
            None,
            vec![dependency(path.clone(), hash)],
            Some(&bytes),
            "test",
        )
        .unwrap();
        assert_eq!(raise_schema(&store, "test").unwrap(), None);
        assert_eq!(store.preview_snapshot().unwrap(), expected);
        let rewrite = |config: &StoreConfig| {
            commit(
                &store,
                None,
                vec![write_doc(path.clone(), Some(hash), config.to_bytes()).unwrap()],
                None,
                "test",
            )
        };
        excess.name = "rename".into();
        assert!(matches!(rewrite(&excess),Err(OpError::Invalid(p)) if p[0].key=="labels"));
        excess.labels = bounded.labels.clone();
        assert!(matches!(rewrite(&excess),Err(OpError::Invalid(p)) if p[0].key=="board.columns"));
        assert_eq!(store.preview_snapshot().unwrap(), expected);
        rewrite(&bounded).unwrap().unwrap();
        expected.docs.insert(path, Hash::of(&bounded.to_bytes()));
        expected.head += 1;
        assert_eq!(store.preview_snapshot().unwrap(), expected);
    }

    #[test]
    fn schema_two_keeps_an_explicit_marker_precondition() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let path = DocPath::config();
        let (mut config, hash) = load_config(&store).unwrap();
        config.schema = 2;
        store
            .write(&path, &config.to_bytes(), Expect::Hash(hash), "setup")
            .unwrap();
        let (observed, hash) = marker(&store).unwrap();
        let mut docs = vec![
            dependency(path.clone(), hash),
            write_doc(
                DocPath::workflow("added").unwrap(),
                None,
                b"name='new'\n[[stages]]\nname='first'\nneeds=[]\n".to_vec(),
            )
            .unwrap(),
        ];
        raise(&store, &mut docs, Some(&observed)).unwrap();
        assert!(matches!(docs[0].action, BatchAction::Check));
        config.name = "renamed".into();
        store
            .write(&path, &config.to_bytes(), Expect::Hash(hash), "other")
            .unwrap();
        let before = store.preview_snapshot().unwrap();
        assert!(
            matches!(store.apply_batch(None,&docs,"test"),Err(StoreError::Stale{path: p,..}) if p==path)
        );
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }

    #[test]
    fn raise_preserves_all_three_batch_shapes_versions_and_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let path = DocPath::config();
        let (raw, hash) = marker(&store).unwrap();
        let text = String::from_utf8(raw.clone()).unwrap();
        let edited = format!("{text}\n[labels.work]\n");
        let workflow = write_doc(
            DocPath::workflow("added").unwrap(),
            None,
            b"name='new'\n[[stages]]\nname='first'\nneeds=[]\n".to_vec(),
        )
        .unwrap();
        for (action, expected) in [
            (None, &text),
            (Some(BatchAction::Check), &text),
            (
                Some(BatchAction::Write(edited.as_bytes().to_vec())),
                &edited,
            ),
        ] {
            let mut docs = vec![workflow.clone()];
            let observed = matches!(action, Some(BatchAction::Check)).then_some(raw.as_slice());
            if let Some(action) = action {
                docs.push(BatchDoc {
                    path: path.clone(),
                    expected: Some(hash),
                    action,
                });
            }
            raise(&store, &mut docs, observed).unwrap();
            assert_eq!(docs.len(), 2);
            assert_eq!(docs[0].path, workflow.path);
            assert_eq!(docs[0].expected, None);
            assert!(
                matches!((&docs[0].action,&workflow.action), (BatchAction::Write(a), BatchAction::Write(b)) if a == b)
            );
            assert_eq!(docs[1].path, path);
            assert_eq!(docs[1].expected, Some(hash));
            assert!(
                matches!(&docs[1].action, BatchAction::Write(b) if *b == expected.replace("schema = 1", "schema = 2").as_bytes())
            );
        }

        // A plan that observed the marker need not already have added its Check. Its
        // first raise must still compare the original version, even after an intervening edit.
        let mut config = store.config().unwrap();
        config.name = "another writer".into();
        store
            .write(&path, &config.to_bytes(), Expect::Hash(hash), "other")
            .unwrap();
        let before = store.preview_snapshot().unwrap();
        let mut docs = vec![workflow];
        raise(&store, &mut docs, Some(&raw)).unwrap();
        assert!(
            matches!(store.apply_batch(None, &docs, "test"), Err(StoreError::Stale {path: p, ..}) if p == path)
        );
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }

    // A doc of the given level: a workflow for 1 and 2; level 3 is a note with a repository
    // resource, written by hand.
    fn doc_of(level: u32) -> BatchDoc {
        let reserved = "01JF3Z8K4T9XQ2M7N5P6R8S0VW";
        let item = format!(
            "+++\nid = \"{reserved}\"\nkind = \"note\"\ntitle = \"x\"\nposition = \"k\"\ncreated = \"2026-12-10T08:05:00Z\"\nupdated = \"2026-12-10T08:05:00Z\"\n\n[[resources]]\nid = \"r4m7qa\"\ngit = \"git@example.org:team/noted_rs.git\"\n+++\n"
        );
        let (path, text) = match level {
            1 => (
                DocPath::workflow("level1").unwrap(),
                "name='x'\n[[stages]]\nname='s'\n",
            ),
            2 => (
                DocPath::workflow("level2").unwrap(),
                "name='x'\n[[stages]]\nname='s'\nneeds=[]\n",
            ),
            _ => (DocPath::item(&reserved.parse().unwrap()), item.as_str()),
        };
        let doc = write_doc(path, None, text.as_bytes().to_vec()).unwrap();
        let BatchAction::Write(bytes) = &doc.action else {
            unreachable!()
        };
        assert_eq!(required_schema(&doc.path, bytes), level);
        doc
    }

    fn store_at(schema: u32) -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let (mut config, hash) = load_config(&store).unwrap();
        config.schema = schema;
        store
            .write(
                &DocPath::config(),
                &config.to_bytes(),
                Expect::Hash(hash),
                "setup",
            )
            .unwrap();
        (dir, store)
    }

    // The schema that the planned marker states, or None when the plan leaves it alone.
    fn planned(store: &Store, mut docs: Vec<BatchDoc>) -> Option<u32> {
        plan_raise(store, &mut docs, None).unwrap();
        docs.iter()
            .find(|d| d.path == DocPath::config())
            .and_then(|d| match &d.action {
                BatchAction::Write(bytes) => Some(parse_config(bytes).unwrap().schema),
                _ => None,
            })
    }

    #[test]
    fn a_batch_raises_to_the_highest_level_it_writes_and_never_down() {
        // (schema of the store, levels of the batch, schema planned or None for no change)
        let cases: [(u32, &[u32], Option<u32>); 15] = [
            (1, &[1], None),
            (1, &[2], Some(2)),
            (1, &[3], Some(3)),
            (1, &[2, 3], Some(3)),
            (1, &[3, 2], Some(3)),
            (1, &[1, 2, 3], Some(3)),
            (1, &[3, 1], Some(3)),
            (2, &[1], None),
            (2, &[2], None),
            (2, &[2, 3], Some(3)),
            (2, &[3], Some(3)),
            (3, &[1], None),
            (3, &[2], None),
            (3, &[3], None),
            (3, &[3, 2, 1], None),
        ];
        for (schema, levels, wanted) in cases {
            let (_dir, store) = store_at(schema);
            let docs = levels.iter().map(|l| doc_of(*l)).collect();
            assert_eq!(planned(&store, docs), wanted, "{schema} {levels:?}");
        }
    }

    #[test]
    fn a_marker_of_the_batch_is_raised_to_the_highest_level_and_left_when_it_states_enough() {
        for (states, level, wanted) in [
            (1, 3, 3),
            (2, 3, 3),
            (1, 2, 2),
            (2, 2, 2),
            (3, 3, 3),
            (3, 2, 3),
        ] {
            let (_dir, store) = store_at(1);
            let (mut config, hash) = load_config(&store).unwrap();
            config.schema = states;
            config.name = "edited".into();
            let marker = write_doc(DocPath::config(), Some(hash), config.to_bytes()).unwrap();
            let mut docs = vec![doc_of(level), marker];
            raise(&store, &mut docs, None).unwrap();
            let BatchAction::Write(bytes) = &docs[1].action else {
                panic!("the marker stays a write");
            };
            let written = parse_config(bytes).unwrap();
            assert_eq!(written.schema, wanted, "{states} {level}");
            assert_eq!(written.name, "edited");
        }
    }
}
