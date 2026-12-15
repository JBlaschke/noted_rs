//! Parked conflicts: the local versions that lost, kept under `.noted/conflicts/<ULID>/`
//! (D12, §7.4).

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use noted_core::store::fsio::write_atomic;
use noted_core::{Change, Conflict, DocPath, Expect, Hash, ItemId, Store};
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
    let record: Parked =
        state::read_json(&path)?.ok_or_else(|| invalid(&path, "missing conflict metadata"))?;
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
    state::write_json(&stage.path().join("meta.json"), record)?;
    fs::rename(stage.path(), dir)?;
    Ok(())
}

/// Reads one parked conflict with both versions.
pub fn read_conflict(store: &Store, id: &str) -> Result<ParkedContent, SyncError> {
    let _lock = state::lock(store)?;
    content(store, id)
}

fn content(store: &Store, id: &str) -> Result<ParkedContent, SyncError> {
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
    let entry = content(store, id)?;
    let path = &entry.meta.path;
    let expect = store
        .read(path)?
        .map_or(Expect::Absent, |(_, h)| Expect::Hash(h));
    let change = store.write(path, &entry.local, expect, actor)?;
    remove(store, id)?;
    Ok(change)
}

/// Removes a parked conflict.
pub fn drop_conflict(store: &Store, id: &str) -> Result<(), SyncError> {
    let _lock = state::lock(store)?;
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
