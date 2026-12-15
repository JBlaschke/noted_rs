//! The store: docs in a directory, written atomically with hash preconditions, and the
//! journal of accepted changes (D9, D10, §5.3).

// Stub of WP-00: WP-12 implements this directory and removes this attribute.
#![allow(unused_variables, dead_code)]

pub mod blobs;
pub mod fsio;
pub mod journal;
pub mod reconcile;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use serde::{Deserialize, Serialize};

use crate::config::StoreConfig;
use crate::hash::Hash;
use crate::path::DocPath;

pub use blobs::{BlobMeta, BlobWriter};

/// The actor name of changes that `reconcile` finds: edits made outside `noted`.
pub const ACTOR_FS: &str = "fs";

/// What a write expects to replace (D9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    /// Whatever is there.
    Any,
    /// No doc at this path (a deleted doc counts as absent).
    Absent,
    /// The doc with this hash.
    Hash(Hash),
}

/// One accepted change: a line of `.noted/changes.jsonl`. `hash` is `None` for a deletion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// The store-wide sequence number, starting at 1, without gaps.
    pub seq: u64,
    /// The doc.
    pub path: DocPath,
    /// The hash of the new bytes; `None` (JSON `null`) when the doc was deleted.
    pub hash: Option<Hash>,
    /// When the change was accepted.
    pub at: jiff::Timestamp,
    /// Who made it.
    pub actor: String,
}

/// A page of the change feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangePage {
    /// The sequence number up to which this page is complete: pass it as `since` next time.
    pub seq: u64,
    /// Whether there are changes after `seq`.
    pub more: bool,
    /// Per path only the newest change, ordered by `seq`.
    pub changes: Vec<Change>,
}

/// Why a store call failed.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The doc is not what the caller expected to replace.
    #[error("{path} was changed in the meantime")]
    Stale {
        /// The doc.
        path: DocPath,
        /// Its hash now; `None` when it does not exist.
        current: Option<Hash>,
    },
    /// The bytes are not valid for the kind of doc.
    #[error("{path} is not valid: {reason}")]
    Invalid {
        /// The doc.
        path: DocPath,
        /// Why.
        reason: String,
    },
    /// The doc or blob is larger than the limit.
    #[error("too large: the limit is {limit} bytes")]
    TooLarge {
        /// The limit in bytes.
        limit: u64,
    },
    /// The bytes written to a blob do not have the expected hash.
    #[error("the blob has the hash {found}, expected {expected}")]
    BlobMismatch {
        /// The hash the caller named.
        expected: Hash,
        /// The hash of the bytes.
        found: Hash,
    },
    /// The directory holds no `noted.toml`.
    #[error("{} is not a noted store (no noted.toml)", .0.display())]
    NotAStore(PathBuf),
    /// The store has a schema this binary does not support.
    #[error("the store has schema {found}; this version of noted supports schema 1")]
    Schema {
        /// The schema found in `noted.toml`.
        found: u32,
    },
    /// A file system error.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// A handle to a store directory. `Send + Sync` and cheap to clone; all clones share the
/// journal position and the subscribers.
#[derive(Debug, Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    dir: PathBuf,
}

impl Store {
    /// Creates a store in `dir` (created if missing; must not already hold a store): writes
    /// `noted.toml` with a fresh id, `workflows/simple.toml`, `.gitignore` and `.noted/`.
    pub fn init(dir: &Path, name: &str) -> Result<Store, StoreError> {
        todo!()
    }

    /// Opens the store in `dir` and runs [`Store::reconcile`].
    pub fn open(dir: &Path) -> Result<Store, StoreError> {
        todo!()
    }

    /// The nearest ancestor of `start` that holds a `noted.toml`; see
    /// [`crate::config::find_store`].
    pub fn discover(start: &Path) -> Option<PathBuf> {
        todo!()
    }

    /// The store directory.
    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    /// The device-state directory `<store>/.noted`.
    pub fn state_dir(&self) -> PathBuf {
        self.inner.dir.join(crate::config::STATE_DIR)
    }

    /// The parsed `noted.toml`.
    pub fn config(&self) -> Result<StoreConfig, StoreError> {
        todo!()
    }

    /// The bytes and hash of a doc; `None` when it does not exist.
    pub fn read(&self, path: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, StoreError> {
        todo!()
    }

    /// Writes a doc: validates the bytes for the doc's kind, checks `expect` under the lock,
    /// replaces the file atomically and journals the change. A write whose bytes equal the
    /// current file is accepted and journals nothing; it returns the newest change of the path.
    pub fn write(
        &self,
        path: &DocPath,
        bytes: &[u8],
        expect: Expect,
        actor: &str,
    ) -> Result<Change, StoreError> {
        todo!()
    }

    /// Deletes a doc. `Expect::Absent` is refused as `Stale` when the doc exists.
    pub fn delete(
        &self,
        path: &DocPath,
        expect: Expect,
        actor: &str,
    ) -> Result<Change, StoreError> {
        todo!()
    }

    /// Every doc with its hash, ordered by path.
    pub fn list(&self) -> Result<Vec<(DocPath, Hash)>, StoreError> {
        todo!()
    }

    /// The sequence number of the newest change; 0 for an empty journal.
    pub fn head_seq(&self) -> u64 {
        todo!()
    }

    /// The changes with `seq > seq`: per path only the newest, ordered by `seq`, at most
    /// `limit` (and at most [`crate::limits::MAX_CHANGE_PAGE`]).
    pub fn changes_since(&self, seq: u64, limit: usize) -> Result<ChangePage, StoreError> {
        todo!()
    }

    /// Compares every doc on disk with the newest journal entry for its path and journals the
    /// differences with the actor [`ACTOR_FS`].
    pub fn reconcile(&self) -> Result<Vec<Change>, StoreError> {
        todo!()
    }

    /// A channel that receives every change accepted from now on, by this process and, through
    /// the journal, by others. Starts the file watcher on first use.
    pub fn subscribe(&self) -> Receiver<Change> {
        todo!()
    }

    /// Stores a blob and returns its hash. Idempotent and atomic. Does not write the
    /// description doc.
    pub fn put_blob(&self, bytes: &[u8]) -> Result<Hash, StoreError> {
        use std::io::Write;
        let limit = crate::limits::MAX_BLOB_BYTES;
        if bytes.len() as u64 > limit { return Err(StoreError::TooLarge { limit }); }
        let mut writer = self.blob_writer()?;
        writer.write_all(bytes)?;
        writer.finish(None)
    }

    /// Starts a blob that arrives in pieces (an upload, a download).
    pub fn blob_writer(&self) -> Result<BlobWriter, StoreError> {
        Ok(BlobWriter::new(self.dir())?)
    }

    /// Whether the bytes of the blob are in the store.
    pub fn has_blob(&self, h: &Hash) -> bool {
        matches!(self.open_blob(h), Ok(Some(_)))
    }

    /// Opens the bytes of a blob for reading; `None` when they are not in the store.
    pub fn open_blob(&self, h: &Hash) -> Result<Option<std::fs::File>, StoreError> {
        Ok(fsio::optional(std::fs::File::open(blobs::blob_path(self.dir(), h)?))?)
    }

    /// The description doc of a blob; `None` when there is none.
    pub fn blob_meta(&self, h: &Hash) -> Result<Option<BlobMeta>, StoreError> {
        let path = DocPath::blob_meta(h);
        self.read(&path)?.map(|(bytes, _)| parse_blob_meta(&path, &bytes)).transpose()
    }
}

fn parse_blob_meta(path: &DocPath, bytes: &[u8]) -> Result<BlobMeta, StoreError> {
    let meta = BlobMeta::parse(bytes).map_err(|e| invalid(path, e))?;
    if Some(meta.sha256) != path.blob_hash() { return Err(invalid(path, "sha256 must match the file name")); }
    Ok(meta)
}

fn invalid(path: &DocPath, reason: impl std::fmt::Display) -> StoreError {
    StoreError::Invalid { path: path.clone(), reason: reason.to_string() }
}
