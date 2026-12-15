//! Parked conflicts: the local versions that lost, kept under `.noted/conflicts/<ULID>/`
//! (D12, §7.4).

// Stub of WP-00: WP-42 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use noted_core::{Change, Conflict, DocPath, Hash, Store};
use serde::{Deserialize, Serialize};

use crate::engine::SyncError;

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
    todo!()
}

/// Reads one parked conflict with both versions.
pub fn read_conflict(store: &Store, id: &str) -> Result<ParkedContent, SyncError> {
    todo!()
}

/// Writes the parked local version over the current doc as a new local edit and removes the
/// parked conflict. The next sync pushes it.
pub fn restore_conflict(store: &Store, id: &str, actor: &str) -> Result<Change, SyncError> {
    todo!()
}

/// Removes a parked conflict.
pub fn drop_conflict(store: &Store, id: &str) -> Result<(), SyncError> {
    todo!()
}
