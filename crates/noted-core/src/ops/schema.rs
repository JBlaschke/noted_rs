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
) -> Result<(), StoreError> {
    if !docs.iter().any(|doc| matches!(&doc.action, BatchAction::Write(b) if required_schema(&doc.path, b) == SCHEMA)) { return Ok(()); }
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
        let (bytes, hash) = marker(store)?;
        let mut doc = dependency(path, hash);
        if let Some(bytes) = raised(&bytes)? {
            doc.action = BatchAction::Write(bytes);
        }
        docs.push(doc);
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
            Ok(None) | Err(StoreError::Stale { .. }) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(StoreError::Stale {
        current: store.read(&path)?.map(|d| d.1),
        path,
    }
    .into())
}
