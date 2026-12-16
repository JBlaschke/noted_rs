use super::*;
use crate::config::StoreConfig;
use crate::item::is_tag;
use crate::label::LabelDef;
use crate::limits::{
    MAX_BOARD_COLUMNS, MAX_LABEL_DESCRIPTION_CHARS, MAX_LABELS, MAX_PLAN_ATTEMPTS,
};

fn valid_name(name: &str) -> Result<(), OpError> {
    if !is_tag(name) {
        return Err(invalid("labels", format!("invalid label name {name:?}")));
    }
    Ok(())
}

fn checked_config(store: &Store, expect: Expect) -> Result<(StoreConfig, Vec<u8>, Hash), OpError> {
    let path = DocPath::config();
    let doc = store.read(&path)?;
    check(&path, doc.as_ref().map(|d| d.1), expect)?;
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
    if config.labels.len() > MAX_LABELS {
        return Err(invalid(
            "labels",
            format!("at most {MAX_LABELS} definitions"),
        ));
    }
    if config.board.columns.len() > MAX_BOARD_COLUMNS {
        return Err(invalid(
            "board.columns",
            format!("at most {MAX_BOARD_COLUMNS} columns"),
        ));
    }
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
        let (mut config, bytes, hash) = checked_config(store, Expect::Hash(*shown))?;
        if let Some(to) = to {
            valid_name(to)?;
            if to == from {
                return Err(invalid("labels", "new name must differ from old name"));
            }
        }

        let mut carriers = Vec::new();
        let mut collision = to.is_some_and(|name| {
            config.labels.contains_key(name) || config.board.columns.iter().any(|c| c == name)
        });
        store.visit_items(|path, doc| {
            let (bytes, hash) = doc?;
            if let Ok(item) = Item::parse(&bytes)
                && path.item_id() == Some(item.id)
            {
                collision = collision || to.is_some_and(|name| item.tags.iter().any(|t| t == name));
                if item.tags.iter().any(|t| t == from) {
                    carriers.push((item, hash));
                }
            }
            Ok(())
        })?;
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
            write_doc(path.clone(), Some(hash), config.to_bytes())?
        } else {
            dependency(path.clone(), hash)
        }];
        for (original, hash) in carriers {
            let mut item = original.clone();
            item.tags.retain(|t| t != from);
            item.tags.extend(to.map(str::to_owned));
            item.updated = change_time();
            let before = original.todo.as_ref().map(|t| (t.state, t.derived_state()));
            let events = state_event(before, &item).into_iter().collect();
            docs.extend(prepare(
                store,
                &mut item,
                Some((&original, hash)),
                events,
                actor,
                None,
            )?);
        }
        #[cfg(test)]
        tests::before_commit();
        match commit(store, Some(head), docs, Some(&bytes), actor) {
            Ok(Some(changes)) => return Ok(changes),
            Ok(None) => continue,
            Err(StoreError::Stale { path: stale, .. }) if stale != path => continue,
            Err(e) => return Err(e.into()),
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
    use std::cell::Cell;

    thread_local! { static INTERLEAVE: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) }; }

    pub(super) fn before_commit() {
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
