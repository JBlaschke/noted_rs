//! Parked conflicts: the local versions that lost, kept under `.noted/conflicts/<ULID>/`
//! (D12, §7.4).

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use noted_core::config::{MIN_SCHEMA, StoreConfig};
use noted_core::store::fsio::write_atomic;
use noted_core::store::required_schema;
use noted_core::{Change, Conflict, DocPath, Expect, Hash, ItemId, Store, StoreError};
use serde::{Deserialize, Serialize};

use crate::engine::SyncError;
use crate::state::{self, invalid, optional};

/// One parked conflict: the content of `meta.json`, plus the directory name as `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parked {
    /// The name of the directory: a ULID made when the version was parked.
    pub id: String,
    /// The doc.
    pub path: DocPath,
    /// When it was parked.
    pub at: jiff::Timestamp,
    /// The hash of the base; `None` when there was none.
    pub base: Option<Hash>,
    /// The hash of the file `local`: the bytes that lost.
    pub local: Hash,
    /// The hash of the file `remote`: the bytes that won at that time.
    pub remote: Hash,
    /// What both sides had changed differently.
    pub conflicts: Vec<Conflict>,
}

/// A parked conflict with both versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParkedContent {
    /// The description.
    pub meta: Parked,
    /// The bytes that lost.
    pub local: Vec<u8>,
    /// The bytes that won at that time.
    pub remote: Vec<u8>,
}

/// The parked conflicts of a store, oldest first.
pub fn conflicts(store: &Store) -> Result<Vec<Parked>, SyncError> {
    let _lock = state::lock(store)?;
    list(store)
}

pub(crate) fn list(store: &Store) -> Result<Vec<Parked>, SyncError> {
    let mut records = Vec::new();
    if let Some(entries) = optional(fs::read_dir(store.state_dir().join("conflicts")))? {
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().filter(|s| s.parse::<ItemId>().is_ok()) else {
                continue;
            };
            records.push(meta(store, id)?);
        }
    }
    records.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    Ok(records)
}

fn directory(store: &Store, id: &str) -> Result<PathBuf, SyncError> {
    id.parse::<ItemId>()
        .map_err(|_| SyncError::NoSuchConflict(id.into()))?;
    Ok(store.state_dir().join("conflicts").join(id))
}

fn meta(store: &Store, id: &str) -> Result<Parked, SyncError> {
    let dir = directory(store, id)?;
    if !dir.try_exists()? {
        return Err(SyncError::NoSuchConflict(id.into()));
    }
    let path = dir.join("meta.json");
    let mut fields: serde_json::Map<String, serde_json::Value> =
        state::read_json(&path)?.ok_or_else(|| invalid(&path, "missing conflict metadata"))?;
    // The directory name is the record id (§7.4). Also accept a description with an
    // explicit matching id, as returned by the public report and status APIs.
    fields.entry("id").or_insert_with(|| id.into());
    let record: Parked = serde_json::from_value(fields.into()).map_err(|e| invalid(&path, e))?;
    if record.id != id {
        return Err(invalid(&path, "conflict id does not match directory"));
    }
    Ok(record)
}

pub(crate) fn park(
    store: &Store,
    record: &Parked,
    local: &[u8],
    remote: &[u8],
) -> Result<(), SyncError> {
    let dir = directory(store, &record.id)?;
    let root = store.state_dir().join("conflicts");
    fs::create_dir_all(&root)?;
    let stage = tempfile::tempdir_in(root)?;
    write_atomic(&stage.path().join("local"), local)?;
    write_atomic(&stage.path().join("remote"), remote)?;
    let path = stage.path().join("meta.json");
    let mut fields = serde_json::to_value(record).map_err(|e| invalid(&path, e))?;
    if let Some(fields) = fields.as_object_mut() {
        fields.remove("id");
    }
    state::write_json(&path, &fields)?;
    fs::rename(stage.path(), dir)?;
    Ok(())
}

/// Reads one parked conflict with both versions.
pub fn read_conflict(store: &Store, id: &str) -> Result<ParkedContent, SyncError> {
    let _lock = state::lock(store)?;
    content(store, id)
}

pub(crate) fn content(store: &Store, id: &str) -> Result<ParkedContent, SyncError> {
    let meta = meta(store, id)?;
    let dir = directory(store, id)?;
    fn checked(path: &Path, expected: Hash) -> Result<Vec<u8>, SyncError> {
        let bytes = state::bounded(File::open(path)?, path)?;
        if Hash::of(&bytes) != expected {
            return Err(invalid(path, "parked bytes do not match hash"));
        }
        Ok(bytes)
    }
    Ok(ParkedContent {
        local: checked(&dir.join("local"), meta.local)?,
        remote: checked(&dir.join("remote"), meta.remote)?,
        meta,
    })
}

/// Writes the parked local version over the current doc as a new local edit and removes the
/// parked conflict. The next sync pushes it.
pub fn restore_conflict(store: &Store, id: &str, actor: &str) -> Result<Change, SyncError> {
    let _lock = state::lock(store)?;
    crate::engine::ensure_park_complete(store, id)?;
    let entry = content(store, id)?;
    let path = &entry.meta.path;
    let dir = directory(store, id)?;
    let intent = dir.join("restore.json");
    let live = store.read(path)?;
    let current = live.as_ref().map(|(_, h)| *h);
    let prior = state::read_json::<Restore>(&intent)?;
    if let Some(prior) = &prior {
        if let Some(done) = state::observed(store, path, prior.since, Some(entry.meta.local))? {
            remove(store, id)?;
            return Ok(done);
        }
        if current != prior.before && current != Some(entry.meta.local) {
            fs::remove_file(intent)?;
            return Err(StoreError::Stale {
                path: path.clone(),
                current,
            }
            .into());
        }
    }
    let before = dir.join("restore.before");
    let clear_refused = || -> Result<(), SyncError> {
        optional(fs::remove_file(&before))?;
        optional(fs::remove_file(&intent))?;
        Ok(())
    };
    if let Err(e) = check_restore_schema(
        store,
        path,
        &entry.local,
        live.as_ref().map(|(b, _)| b.as_slice()),
    ) {
        if matches!(
            e,
            StoreError::SchemaDown { .. } | StoreError::NeedsSchema { .. }
        ) {
            clear_refused()?;
        }
        return Err(e.into());
    }
    if prior.is_none() {
        // If removing the record fails after a successful replacement, preserve the draft
        // that was overwritten as well as the parked versions. Retrying checks the journal
        // before it can overwrite another edit made in the meantime.
        if let Some((bytes, h)) = &live
            && *h != entry.meta.local
        {
            write_atomic(&before, bytes)?;
        }
        state::write_json(
            &intent,
            &Restore {
                before: current,
                since: store.plan_head()?,
            },
        )?;
    }
    let expect = current.map_or(Expect::Absent, Expect::Hash);
    let change = match store.write(path, &entry.local, expect, actor) {
        Ok(change) => change,
        Err(e @ (StoreError::SchemaDown { .. } | StoreError::NeedsSchema { .. })) => {
            clear_refused()?;
            return Err(e.into());
        }
        Err(e @ StoreError::Stale { .. }) => {
            fs::remove_file(intent)?;
            return Err(e.into());
        }
        Err(e) => return Err(e.into()),
    };
    remove(store, id)?;
    Ok(change)
}

// Check before creating restore evidence. Store::write repeats admission under its lock.
fn check_restore_schema(
    store: &Store,
    path: &DocPath,
    bytes: &[u8],
    live: Option<&[u8]>,
) -> Result<(), StoreError> {
    let required = required_schema(path, bytes);
    let schema = if *path == DocPath::config() {
        let to = StoreConfig::parse(bytes)
            .map_err(|e| StoreError::Invalid {
                path: path.clone(),
                reason: e.to_string(),
            })?
            .schema;
        if let Some(from) = live.and_then(declared_schema)
            && to < from
        {
            return Err(StoreError::SchemaDown { from, to });
        }
        to
    } else if required > MIN_SCHEMA {
        store.config()?.schema
    } else {
        return Ok(());
    };
    if required > schema {
        return Err(StoreError::NeedsSchema {
            path: path.clone(),
            needs: required,
            states: schema,
        });
    }
    Ok(())
}

// Like the store's locked check, read just the declaration from the observed
// bytes. Invalid or missing config fields elsewhere do not erase a readable schema.
fn declared_schema(bytes: &[u8]) -> Option<u32> {
    #[derive(Deserialize)]
    struct Header {
        schema: u32,
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    Some(toml::from_slice::<Header>(bytes).ok()?.schema)
}

#[derive(Serialize, Deserialize)]
struct Restore {
    before: Option<Hash>,
    since: u64,
}

/// Removes a parked conflict.
pub fn drop_conflict(store: &Store, id: &str) -> Result<(), SyncError> {
    let _lock = state::lock(store)?;
    crate::engine::ensure_park_complete(store, id)?;
    remove(store, id)
}

pub(crate) fn remove(store: &Store, id: &str) -> Result<(), SyncError> {
    let dir = directory(store, id)?;
    if !dir.try_exists()? {
        return Err(SyncError::NoSuchConflict(id.into()));
    }
    // A reader must see either the complete record or no record, even across interruption.
    let trash = tempfile::tempdir_in(store.state_dir().join("conflicts"))?;
    fs::rename(dir, trash.path().join("removed"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_restore_checks_its_original_intent_before_schema_preflight() {
        for installed in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let store = Store::init(root.path(), "test").unwrap();
            let path = DocPath::config();
            let (before, seen) = store.read(&path).unwrap().unwrap();
            let mut draft = store.config().unwrap();
            draft.name = "parked draft".into();
            let local = draft.to_bytes();
            let record = Parked {
                id: ItemId::generate().to_string(),
                path: path.clone(),
                at: jiff::Timestamp::now(),
                base: None,
                local: Hash::of(&local),
                remote: seen,
                conflicts: vec![],
            };
            park(&store, &record, &local, &before).unwrap();
            let dir = directory(&store, &record.id).unwrap();
            write_atomic(&dir.join("restore.before"), &before).unwrap();
            state::write_json(
                &dir.join("restore.json"),
                &Restore {
                    before: Some(seen),
                    since: store.plan_head().unwrap(),
                },
            )
            .unwrap();

            let applied = installed.then(|| {
                store
                    .write(&path, &local, Expect::Hash(seen), "restore")
                    .unwrap()
            });
            // Another writer raised the marker while the restore was interrupted.
            let expected = if installed { record.local } else { seen };
            noted_core::ops::set_columns(&store, &["work".into()], Expect::Hash(expected), "test")
                .unwrap();
            let raised = store.read(&path).unwrap().unwrap();
            let result = restore_conflict(&store, &record.id, "restore");
            if let Some(change) = applied {
                assert_eq!(result.unwrap(), change);
                assert!(!dir.exists());
            } else {
                assert!(
                    matches!(result, Err(SyncError::Store(StoreError::Stale { current: Some(h), .. })) if h == raised.1)
                );
                assert!(!dir.join("restore.json").exists());
                assert_eq!(fs::read(dir.join("restore.before")).unwrap(), before);
                assert_eq!(read_conflict(&store, &record.id).unwrap().local, local);
            }
            assert_eq!(store.read(&path).unwrap().unwrap(), raised);
        }
    }
}
