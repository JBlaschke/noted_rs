//! The sync loop: pull, merge, push, repeat on a stale push (§7.2).

// Stub of WP-00: WP-42 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::path::PathBuf;

use noted_core::config::BlobPolicy;
use noted_core::{DocPath, ItemId, Store, StoreError};
use serde::{Deserialize, Serialize};

use crate::conflicts::Parked;
use crate::remote::{Remote, RemoteError};

/// How to sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOptions {
    /// Compare only and report what would happen; write nothing on either side.
    pub dry_run: bool,
    /// Whether to fetch missing blob bytes in this run.
    pub blobs: BlobPolicy,
    /// The actor of the local writes.
    pub actor: String,
}

/// What a sync did or, for a dry run, would do.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncReport {
    /// Docs taken from the server (written or deleted locally, merges not counted).
    pub pulled: usize,
    /// Docs sent to the server (written or deleted there).
    pub pushed: usize,
    /// Docs that both sides had changed and that were merged.
    pub merged: usize,
    /// The local versions that lost a conflict in this run.
    pub parked: Vec<Parked>,
    /// The number of pull-and-push rounds.
    pub rounds: u32,
    /// Docs that still differ from the server after the last round (every push of the last
    /// allowed round that was stale). Empty after a complete sync.
    pub pending: Vec<DocPath>,
    /// What happened per doc, in the order it happened.
    pub actions: Vec<SyncAction>,
    /// Whether this was a dry run.
    pub dry_run: bool,
}

/// One step of a sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncAction {
    /// The doc.
    pub path: DocPath,
    /// What was done with it.
    pub kind: ActionKind,
}

/// What a sync did with a doc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    /// The server's version was written locally.
    Pulled,
    /// The doc was deleted locally because the server deleted it.
    DeletedLocal,
    /// Both sides had changed it; the merge was written locally.
    Merged,
    /// As `Merged`, with a conflict: the local version was parked.
    Parked,
    /// The local version was sent to the server.
    Pushed,
    /// The doc was deleted on the server because it was deleted locally.
    DeletedRemote,
}

/// The sync state of a store, read without contacting the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatus {
    /// The base URL of the remote; `None` when the store has none.
    pub remote: Option<String>,
    /// When the last sync finished.
    pub last_sync: Option<jiff::Timestamp>,
    /// The server's sequence number up to which changes were pulled.
    pub last_seq: u64,
    /// The docs whose local version differs from the base: what the next sync pushes.
    pub pending: Vec<DocPath>,
    /// The parked conflicts, oldest first.
    pub parked: Vec<Parked>,
}

/// Why a sync call failed. What was done before the failure stays done; running `sync` again
/// continues from the hashes on disk.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    /// The store has no remote.
    #[error("this store has no remote; set one with `noted remote set URL`")]
    NoRemote,
    /// The server serves a different store.
    #[error("the server holds a different store ({remote}) than this one ({local})")]
    WrongStore {
        /// The id in the local `noted.toml`.
        local: ItemId,
        /// The id the server reported.
        remote: ItemId,
    },
    /// The server's protocol or schema is newer than this binary supports.
    #[error("the server uses {what} {found}; this version of noted supports up to {supported}")]
    Unsupported {
        /// `protocol` or `schema`.
        what: &'static str,
        /// The server's value.
        found: u32,
        /// The newest value this binary supports.
        supported: u32,
    },
    /// A call to the server failed.
    #[error(transparent)]
    Remote(#[from] RemoteError),
    /// The local store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A file under `.noted/sync/` or `.noted/conflicts/`, `local.toml` or `credentials.toml`
    /// cannot be understood.
    #[error("{}: {reason}", .path.display())]
    State {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// No parked conflict with this id.
    #[error("no parked conflict {0:?}")]
    NoSuchConflict(String),
    /// `clone_store` into a directory that is not empty.
    #[error("{} is not empty", .0.display())]
    NotEmpty(PathBuf),
    /// A file system error outside the store's docs.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Syncs the store with the remote: the algorithm of §7.2.
pub fn sync(
    store: &Store,
    remote: &dyn Remote,
    opts: &SyncOptions,
) -> Result<SyncReport, SyncError> {
    todo!()
}

/// The sync state of the store. Contacts no server.
pub fn status(store: &Store) -> Result<SyncStatus, SyncError> {
    todo!()
}
