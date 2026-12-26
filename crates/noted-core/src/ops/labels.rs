use super::*;
use crate::config::StoreConfig;
use crate::item::is_tag;
use crate::label::LabelDef;
use crate::limits::{MAX_LABEL_DESCRIPTION_CHARS, MAX_PLAN_ATTEMPTS};

fn valid_name(name: &str) -> Result<(), OpError> {
    if !is_tag(name) {
        return Err(invalid("labels", format!("invalid label name {name:?}")));
    }
    Ok(())
}

fn checked_config(store: &Store, expect: Expect) -> Result<(StoreConfig, Vec<u8>, Hash), OpError> {
    let path = DocPath::config();
    let doc = checked_doc(store, &path, expect)?;
    let (bytes, hash) = doc.ok_or_else(|| StoreError::NotAStore(store.dir().into()))?;
    Ok((crate::store::parse_config(&bytes)?, bytes, hash))
}

/// Adds and removes labels on one item.
pub fn set_labels(
    store: &Store,
    id: &ItemId,
    add: &[String],
    remove: &[String],
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    change(store, id, expect, actor, |item| {
        for name in remove.iter().chain(add) {
            valid_name(name)?;
        }
        let removed: BTreeSet<_> = remove.iter().collect();
        item.tags.retain(|tag| !removed.contains(tag));
        item.tags.extend_from_slice(add);
        Ok(None)
    })
}

/// Creates or updates a label definition.
pub fn define_label(
    store: &Store,
    name: &str,
    def: LabelDef,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    let (mut config, _, hash) = checked_config(store, expect)?;
    valid_name(name)?;
    if def.description.as_ref().is_some_and(|s| {
        s.contains(['\r', '\n']) || s.chars().count() > MAX_LABEL_DESCRIPTION_CHARS
    }) {
        return Err(invalid(
            &format!("labels.{name}.description"),
            format!("expected one line of at most {MAX_LABEL_DESCRIPTION_CHARS} characters"),
        ));
    }
    config.labels.insert(name.to_owned(), def);
    let doc = write_doc(DocPath::config(), Some(hash), config.to_bytes())?;
    apply(store, vec![doc], actor)?
        .pop()
        .ok_or_else(|| StoreError::Io(std::io::Error::other("missing config change")).into())
}

/// Renames a label in its definition, columns and carriers.
pub fn rename_label(
    store: &Store,
    from: &str,
    to: &str,
    config: &Hash,
    actor: &str,
) -> Result<Vec<Change>, OpError> {
    edit_carriers(store, from, Some(to), config, actor)
}

/// Removes a label from its definition, columns and carriers.
pub fn delete_label(
    store: &Store,
    name: &str,
    config: &Hash,
    actor: &str,
) -> Result<Vec<Change>, OpError> {
    edit_carriers(store, name, None, config, actor)
}

fn edit_carriers(
    store: &Store,
    from: &str,
    to: Option<&str>,
    shown: &Hash,
    actor: &str,
) -> Result<Vec<Change>, OpError> {
    let path = DocPath::config();
    for _ in 0..MAX_PLAN_ATTEMPTS {
        let head = store.plan_head()?;
        let (config, bytes, hash) = checked_config(store, Expect::Hash(*shown))?;
        if let Some(to) = to {
            valid_name(to)?;
            if to == from {
                return Err(invalid("labels", "new name must differ from old name"));
            }
        }

        let plan = plan_carriers(store, config, hash, from, to, actor);
        #[cfg(test)]
        tests::after_plan();
        let docs = match plan {
            Ok(docs) => docs,
            Err(error) => {
                // Refusals need the same marker precondition as a successful edit, even
                // for an unjournaled replacement. A check-only batch hashes the live file.
                store.apply_batch(None, &[dependency(path.clone(), *shown)], actor)?;
                return Err(error);
            }
        };
        match commit(store, Some(head), docs, Some(&bytes), actor) {
            Ok(Some(changes)) => return Ok(changes),
            Ok(None) => continue,
            Err(OpError::Store(StoreError::Stale { path: stale, .. })) if stale != path => continue,
            Err(e) => return Err(e),
        }
    }
    store.apply_batch(None, &[dependency(path.clone(), *shown)], actor)?;
    Err(StoreError::Stale {
        current: Some(*shown),
        path,
    }
    .into())
}

fn plan_carriers(
    store: &Store,
    mut config: StoreConfig,
    hash: Hash,
    from: &str,
    to: Option<&str>,
    actor: &str,
) -> Result<Vec<BatchDoc>, OpError> {
    let path = DocPath::config();
    let mut scanned = Vec::new();
    store.visit_items(|path, doc| {
        let (bytes, hash) = doc?;
        scanned.push((path, bytes, hash));
        Ok(())
    })?;

    let mut carriers = Vec::new();
    let mut collision = to.is_some_and(|name| {
        config.labels.contains_key(name) || config.board.columns.iter().any(|c| c == name)
    });
    for (path, bytes, hash) in scanned {
        if let Ok(item) = Item::parse(&bytes)
            && path.item_id() == Some(item.id)
        {
            collision = collision || to.is_some_and(|name| item.tags.iter().any(|t| t == name));
            if item.tags.iter().any(|t| t == from) {
                carriers.push((item, hash));
            }
        }
    }
    if let Some(to) = to
        && collision
    {
        return Err(OpError::LabelExists(to.into()));
    }

    let def = config.labels.remove(from);
    let column = config.board.columns.iter().position(|c| c == from);
    let config_changed = def.is_some() || column.is_some();
    if !config_changed && carriers.is_empty() {
        return Err(OpError::UnknownLabel(from.into()));
    }
    if let (Some(to), Some(def)) = (to, def) {
        config.labels.insert(to.into(), def);
    }
    if let Some(i) = column {
        if let Some(to) = to {
            config.board.columns[i] = to.into();
        } else {
            config.board.columns.remove(i);
        }
    }
    let mut docs = vec![if config_changed {
        write_doc(path, Some(hash), config.to_bytes())?
    } else {
        dependency(path, hash)
    }];
    let mut read = store.doc_reader(true);
    for (original, hash) in carriers {
        let mut item = original.clone();
        item.tags.retain(|t| t != from);
        item.tags.extend(to.map(str::to_owned));
        item.updated = change_time();
        let before = original.todo.as_ref().map(|t| (t.state, t.derived_state()));
        let events = state_event(before, &item).into_iter().collect();
        docs.extend(prepare_with_reader(
            &mut read,
            &mut item,
            Some((&original, hash)),
            events,
            actor,
            None,
        )?);
    }
    Ok(docs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! { static INTERLEAVE: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) }; }

    pub(super) fn after_plan() {
        if let Some(compete) = INTERLEAVE.take() {
            compete();
        }
    }

    fn interleave(compete: impl FnOnce() + 'static) {
        INTERLEAVE.set(Some(Box::new(compete)));
    }

    fn setup() -> (tempfile::TempDir, Store, Hash) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        define_label(&store, "old", LabelDef::default(), Expect::Any, "setup").unwrap();
        let hash = load_config(&store).unwrap().1;
        (dir, store, hash)
    }

    fn carrier(store: &Store) -> ItemId {
        create_item(
            store,
            &Index::build(store).unwrap(),
            NewItem {
                title: "Note".into(),
                tags: vec!["old".into()],
                ..Default::default()
            },
            "other",
        )
        .unwrap()
        .0
    }

    #[test]
    fn rename_replans_and_discovers_new_carrier() {
        let (_dir, store, hash) = setup();
        let other = store.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        interleave(move || tx.send(carrier(&other)).unwrap());
        let changed = rename_label(&store, "old", "new", &hash, "rename").unwrap();
        let id = rx.try_recv().unwrap();
        assert_eq!(
            changed.iter().map(|c| c.path.clone()).collect::<Vec<_>>(),
            [DocPath::config(), DocPath::item(&id), DocPath::events(&id)]
        );
        assert_eq!(load_item(&store, &id).unwrap().0.tags, ["new"]);
        let log = crate::events::parse(&store.read(&DocPath::events(&id)).unwrap().unwrap().0);
        assert_eq!(log.len(), 2);
        assert_eq!(
            log[1].kind,
            EventKind::Labels {
                added: vec!["new".into()],
                removed: vec!["old".into()]
            }
        );
    }

    #[test]
    fn destination_first_carried_during_a_plan_is_a_collision() {
        let (_dir, store, hash) = setup();
        let source = carrier(&store);
        let original = store.preview_snapshot().unwrap();
        let other = store.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        interleave(move || {
            create_item(
                &other,
                &Index::build(&other).unwrap(),
                NewItem {
                    title: "Concurrent note".into(),
                    tags: vec!["new".into()],
                    ..Default::default()
                },
                "other",
            )
            .unwrap();
            tx.send(other.preview_snapshot().unwrap()).unwrap();
        });
        assert!(
            matches!(rename_label(&store, "old", "new", &hash, "rename"), Err(OpError::LabelExists(s)) if s == "new")
        );
        let after = store.preview_snapshot().unwrap();
        assert_eq!(after, rx.try_recv().unwrap());
        for path in [
            DocPath::config(),
            DocPath::item(&source),
            DocPath::events(&source),
        ] {
            assert_eq!(after.docs[&path], original.docs[&path]);
        }
    }

    #[test]
    fn stale_carrier_or_log_without_a_head_move_is_reread() {
        for edit_item in [false, true] {
            let (_dir, store, hash) = setup();
            let id = carrier(&store);
            let other = store.clone();
            let log = DocPath::events(&id);
            let (mut item, _) = load_item(&store, &id).unwrap();
            let mut prefix = store.read(&log).unwrap().unwrap().0;
            if edit_item {
                item.title = "edited".into();
                interleave(move || {
                    std::fs::write(
                        other.dir().join(DocPath::item(&id).as_str()),
                        item.to_bytes(),
                    )
                    .unwrap()
                });
            } else {
                prefix.extend_from_slice(b"unknown record\n");
                let bytes = prefix.clone();
                let file = other.dir().join(log.as_str());
                interleave(move || std::fs::write(file, bytes).unwrap());
            }
            delete_label(&store, "old", &hash, "delete").unwrap();
            let item = load_item(&store, &id).unwrap().0;
            assert!(item.tags.is_empty());
            assert_eq!(item.title, if edit_item { "edited" } else { "Note" });
            let bytes = store.read(&log).unwrap().unwrap().0;
            let delta = crate::events::parse(bytes.strip_prefix(prefix.as_slice()).unwrap());
            assert_eq!(delta.len(), 1);
            assert_eq!(
                delta[0].kind,
                EventKind::Labels {
                    added: vec![],
                    removed: vec!["old".into()]
                }
            );
        }
    }

    #[test]
    fn competing_config_write_refuses_original_intent() {
        let (_dir, store, hash) = setup();
        carrier(&store);
        let other = store.clone();
        let mut before = store.preview_snapshot().unwrap();
        interleave(move || {
            define_label(
                &other,
                "extra",
                LabelDef::default(),
                Expect::Hash(hash),
                "other",
            )
            .unwrap();
        });
        let result = delete_label(&store, "old", &hash, "delete");
        let current = load_config(&store).unwrap().1;
        assert!(
            matches!(result, Err(OpError::Store(StoreError::Stale { path, current: Some(h) })) if path == DocPath::config() && h == current)
        );
        before.head += 1;
        before.docs.insert(DocPath::config(), current);
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }

    #[test]
    fn planning_refusals_check_the_shown_marker_even_without_a_head_move() {
        for writer in [None, Some("journaled"), Some("hand-edit")] {
            let (_dir, store, _) = setup();
            let id = carrier(&store);
            set_labels(&store, &id, &["reading".into()], &[], Expect::Any, "setup").unwrap();
            store
                .write(
                    &DocPath::events(&id),
                    &vec![b'x'; MAX_DOC_BYTES as usize - 1],
                    Expect::Any,
                    "setup",
                )
                .unwrap();

            for (from, to) in [("old", Some("reading")), ("missing", None), ("old", None)] {
                let (mut config, shown) = load_config(&store).unwrap();
                let mut expected = store.preview_snapshot().unwrap();
                config.name.push('x');
                let bytes = config.to_bytes();
                let replacement = Hash::of(&bytes);
                let path = DocPath::config();
                if let Some(writer) = writer {
                    let other = store.clone();
                    expected.docs.insert(path.clone(), replacement);
                    if writer == "journaled" {
                        expected.head += 1;
                        interleave(move || {
                            other
                                .write(&DocPath::config(), &bytes, Expect::Hash(shown), "other")
                                .unwrap();
                        });
                    } else {
                        interleave(move || {
                            let tmp = other.dir().join("replacement.toml");
                            std::fs::write(&tmp, bytes).unwrap();
                            std::fs::rename(tmp, other.dir().join(DocPath::config().as_str()))
                                .unwrap();
                        });
                    }
                }
                let error = match to {
                    Some(to) => rename_label(&store, from, to, &shown, "rename"),
                    None => delete_label(&store, from, &shown, "delete"),
                }
                .unwrap_err();
                if writer.is_some() {
                    assert!(
                        matches!(error, OpError::Store(StoreError::Stale { path: p, current: Some(h) }) if p == path && h == replacement)
                    );
                } else {
                    match (from, to) {
                        (_, Some(to)) => {
                            assert!(matches!(error, OpError::LabelExists(s) if s == to))
                        }
                        ("missing", _) => {
                            assert!(matches!(error, OpError::UnknownLabel(s) if s == from))
                        }
                        _ => assert!(matches!(
                            error,
                            OpError::Store(StoreError::TooLarge {
                                limit: MAX_DOC_BYTES
                            })
                        )),
                    }
                }
                assert_eq!(store.preview_snapshot().unwrap(), expected);
            }
        }
    }

    #[test]
    fn invalid_bulk_rewrite_reports_the_unjournaled_marker_repair_as_stale() {
        let (_dir, store, repaired) = setup();
        carrier(&store);
        let path = DocPath::config();
        let file = store.dir().join(path.as_str());
        let mut config = store.config().unwrap();
        let repair = config.to_bytes();
        config.board.columns = (0..=crate::limits::MAX_BOARD_COLUMNS)
            .map(|i| format!("c{i}"))
            .collect();
        std::fs::write(&file, config.to_bytes()).unwrap();
        let shown = load_config(&store).unwrap().1;
        let mut expected = store.preview_snapshot().unwrap();
        expected.docs.insert(path.clone(), repaired);
        interleave(move || std::fs::write(file, repair).unwrap());
        assert!(
            matches!(rename_label(&store, "old", "new", &shown, "rename"), Err(OpError::Store(StoreError::Stale { path: p, current: Some(h) })) if p == path && h == repaired)
        );
        assert_eq!(store.preview_snapshot().unwrap(), expected);
    }

    #[test]
    fn invalid_bulk_promotion_replans_on_an_unjournaled_carrier_repair() {
        let (_dir, store, _) = setup();
        let id = carrier(&store);
        let path = DocPath::item(&id);
        let log = DocPath::events(&id);
        let file = store.dir().join(path.as_str());
        let (mut item, _) = load_item(&store, &id).unwrap();
        let repair = item.to_bytes();
        item.resources.push(Resource {
            id: "res001".into(),
            url: "https://example.invalid/".into(),
            file: None,
            git: None,
            git_ref: None,
            git_pin: None,
            title: None,
            note: Some("first\nsecond".into()),
            archive: None,
            archived_at: None,
            extra: Default::default(),
        });
        std::fs::write(&file, item.to_bytes()).unwrap();
        let mut config = store.config().unwrap();
        config.schema = crate::config::MIN_SCHEMA;
        config.labels.clear(); // "old" is carried only; the multiline note alone needs a raise.
        config.board.columns = (0..=crate::limits::MAX_BOARD_COLUMNS)
            .map(|i| format!("c{i}"))
            .collect();
        std::fs::write(
            store.dir().join(DocPath::config().as_str()),
            config.to_bytes(),
        )
        .unwrap();
        let shown = load_config(&store).unwrap().1;
        let mut expected = store.preview_snapshot().unwrap();
        let prefix = store.read(&log).unwrap().unwrap().0;
        interleave(move || std::fs::write(file, repair).unwrap());
        let changes = delete_label(&store, "old", &shown, "delete").unwrap();
        assert_eq!(
            changes.iter().map(|c| &c.path).collect::<Vec<_>>(),
            [&path, &log]
        );
        for change in changes {
            expected.docs.insert(change.path, change.hash.unwrap());
        }
        expected.head += 2;
        assert_eq!(store.preview_snapshot().unwrap(), expected);
        let item = load_item(&store, &id).unwrap().0;
        assert!(item.tags.is_empty() && item.resources.is_empty());
        let bytes = store.read(&log).unwrap().unwrap().0;
        let suffix = bytes.strip_prefix(prefix.as_slice()).unwrap();
        let events = crate::events::parse(suffix);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            EventKind::Labels {
                added: vec![],
                removed: vec!["old".into()]
            }
        );
        assert_eq!(suffix, events[0].to_line().as_bytes());
    }

    #[test]
    fn head_moves_on_every_plan_until_the_attempt_limit() {
        fn schedule(store: Store, path: DocPath, attempt: usize) {
            interleave(move || {
                store
                    .write(&path, attempt.to_string().as_bytes(), Expect::Any, "other")
                    .unwrap();
                if attempt < MAX_PLAN_ATTEMPTS {
                    schedule(store, path, attempt + 1);
                }
            });
        }
        let (_dir, store, hash) = setup();
        carrier(&store);
        let mut before = store.preview_snapshot().unwrap();
        let log = DocPath::events(&ItemId::generate());
        schedule(store.clone(), log.clone(), 1);
        assert!(
            matches!(rename_label(&store,"old","new",&hash,"rename"), Err(OpError::Store(StoreError::Stale { path, current: Some(h) })) if path==DocPath::config() && h==hash)
        );
        before
            .docs
            .insert(log, Hash::of(MAX_PLAN_ATTEMPTS.to_string().as_bytes()));
        before.head += MAX_PLAN_ATTEMPTS as u64;
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }
}
