//! The sync state of a store: `.noted/sync/state.json`, the base copies under
//! `.noted/sync/base/` and the token in `.noted/credentials.toml` (§4.1, §4.6, §7.2).

// Stub of WP-00: WP-42 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::collections::BTreeMap;

use noted_core::{DocPath, Hash, ItemId, Store};
use serde::{Deserialize, Serialize};

use crate::engine::SyncError;

/// The content of `.noted/sync/state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncState {
    /// The schema of this file: 1.
    pub schema: u32,
    /// The base URL of the server this state belongs to.
    pub remote: String,
    /// The id of the store on both sides.
    pub store_id: ItemId,
    /// The server's sequence number up to which changes were pulled.
    pub last_seq: u64,
    /// When the last sync finished; `None` (JSON `null`) before the first.
    pub last_sync: Option<jiff::Timestamp>,
    /// Per doc the base: the version both sides last agreed on.
    pub docs: BTreeMap<DocPath, DocState>,
}

/// The base of one doc.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocState {
    /// The hash of the base copy under `.noted/sync/base/<path>`.
    pub hash: Hash,
}

impl SyncState {
    /// Reads the state of a store; `None` when it never synced.
    pub fn load(store: &Store) -> Result<Option<SyncState>, SyncError> {
        todo!()
    }

    /// Writes the state atomically.
    pub fn save(&self, store: &Store) -> Result<(), SyncError> {
        todo!()
    }
}

/// Reads the base copy of a doc; `None` when there is none.
pub fn read_base(store: &Store, path: &DocPath) -> Result<Option<Vec<u8>>, SyncError> {
    todo!()
}

/// Writes (`Some`) or removes (`None`) the base copy of a doc, atomically. The caller writes
/// the base copy before the state file.
pub fn write_base(store: &Store, path: &DocPath, bytes: Option<&[u8]>) -> Result<(), SyncError> {
    todo!()
}

/// Reads the API token of the store's remote from `.noted/credentials.toml`.
pub fn load_token(store: &Store) -> Result<Option<String>, SyncError> {
    todo!()
}

/// Writes (`Some`) or removes (`None`) the API token; the file has mode 0600.
pub fn save_token(store: &Store, token: Option<&str>) -> Result<(), SyncError> {
    todo!()
}
