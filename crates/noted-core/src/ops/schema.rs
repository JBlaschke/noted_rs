use super::*;
use crate::config::{SCHEMA, StoreConfig};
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

// Change only the value, retaining comments, BOM, and empty user-written tables.
fn raised(bytes: &[u8]) -> Result<Option<Vec<u8>>, StoreError> {
    if parse_config(bytes)?.schema == SCHEMA {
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
        SCHEMA.to_string().bytes(),
    );
    Ok(Some(out))
}

pub(super) fn raise(
    store: &Store,
    docs: &mut Vec<BatchDoc>,
    observed: Option<&[u8]>,
) -> Result<(), OpError> {
    plan_raise(store, docs, observed)?;
    if let Some(doc) = docs.iter().find(|d| d.path == DocPath::config())
        && let BatchAction::Write(bytes) = &doc.action
    {
        use crate::limits::{MAX_BOARD_COLUMNS, MAX_LABELS};
        let config = parse_config(bytes)?;
        if config.labels.len() > MAX_LABELS {
            return Err(invalid(
                "labels",
                format!("at most {MAX_LABELS} label definitions are allowed"),
            ));
        }
        if config.board.columns.len() > MAX_BOARD_COLUMNS {
            return Err(invalid(
                "board.columns",
                format!("at most {MAX_BOARD_COLUMNS} board columns are allowed"),
            ));
        }
    }
    Ok(())
}

fn plan_raise(
    store: &Store,
    docs: &mut Vec<BatchDoc>,
    observed: Option<&[u8]>,
) -> Result<(), StoreError> {
    let needs_raise = docs.iter().any(|doc| match &doc.action {
        BatchAction::Write(bytes) => required_schema(&doc.path, bytes) == SCHEMA,
        _ => false,
    });
    if !needs_raise {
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
        if let Some(bytes) = raised(bytes)? {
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
        if let Some(bytes) = raised(bytes)? {
            docs.push(BatchDoc {
                path,
                expected: Some(hash),
                action: BatchAction::Write(bytes),
            });
        }
    }
    Ok(())
}

/// Raises a store whose documents require a newer schema.
pub fn raise_schema(store: &Store, actor: &str) -> Result<Option<Change>, OpError> {
    let path = DocPath::config();
    'plan: for _ in 0..crate::limits::MAX_PLAN_ATTEMPTS {
        let head = store.plan_head()?;
        let (bytes, hash) = marker(store)?;
        let inconsistent = store.inconsistent_docs()?;
        let mut config = dependency(path.clone(), hash);
        if !inconsistent.is_empty()
            && let Some(bytes) = raised(&bytes)?
        {
            config.action = BatchAction::Write(bytes);
        }
        let mut docs = vec![config];
        for (p, h) in inconsistent {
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

    #[test]
    fn schema_two_keeps_an_explicit_marker_precondition() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let path = DocPath::config();
        let (mut config, hash) = load_config(&store).unwrap();
        config.schema = SCHEMA;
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
}
