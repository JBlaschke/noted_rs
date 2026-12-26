//! The store: docs in a directory, written atomically with hash preconditions, and the
//! journal of accepted changes (D9, D10, §5.3).

mod batch;
pub mod blobs;
#[cfg(test)]
mod crash_test;
pub mod fsio;
pub mod journal;
mod operation;
pub mod reconcile;
mod watch;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Seek};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::config::StoreConfig;
use crate::hash::Hash;
use crate::id::ItemId;
use crate::item::Item;
use crate::limits::MAX_DOC_BYTES;
use crate::path::{DocKind, DocPath};
use crate::workflow::Workflow;
use journal::Journal;

pub use batch::{BatchAction, BatchDoc};
pub(crate) type DocRead = Result<Option<(Vec<u8>, Hash)>, StoreError>;
pub use blobs::{BlobMeta, BlobWriter};

/// The actor name of changes that `reconcile` finds: edits made outside `noted`.
pub const ACTOR_FS: &str = "fs";

/// Live document hashes, store identity and durable journal boundary observed together.
#[derive(Debug, PartialEq, Eq)]
pub struct PreviewSnapshot {
    /// Identity in the observed store marker.
    pub id: ItemId,
    /// Last durable journal sequence at observation.
    pub head: u64,
    /// Hashes of the live files, including edits not yet reconciled.
    pub docs: BTreeMap<DocPath, Hash>,
}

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
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub hash: Option<Hash>,
    /// When the change was accepted.
    pub at: jiff::Timestamp,
    /// Who made it.
    pub actor: String,
}

impl Change {
    fn new(seq: u64, path: &DocPath, hash: Option<Hash>, actor: &str) -> Self {
        let now = jiff::Timestamp::now();
        Self {
            seq,
            path: path.clone(),
            hash,
            at: jiff::Timestamp::from_second(now.as_second()).unwrap_or(now),
            actor: actor.to_owned(),
        }
    }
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
    /// The doc needs a higher schema than `noted.toml` states.
    #[error("{path} needs schema {needs} and noted.toml states {states}")]
    NeedsSchema {
        /// The doc.
        path: DocPath,
        /// The lowest schema that can hold it.
        needs: u32,
        /// The schema that `noted.toml` states.
        states: u32,
    },
    #[error("cannot lower schema from {from} to {to}")]
    SchemaDown { from: u32, to: u32 },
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
    #[error(
        "the store has schema {found}; this version of noted supports schemas {} to {}",
        crate::config::MIN_SCHEMA,
        crate::config::SCHEMA
    )]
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
    id: ItemId,
    journal: Mutex<Journal>,
}

impl Store {
    /// Creates a store in `dir` (created if missing; must not already hold a store): writes
    /// `noted.toml` with a fresh id, `workflows/simple.toml`, `.gitignore` and `.noted/`.
    pub fn init(dir: &Path, name: &str) -> Result<Store, StoreError> {
        fs::create_dir_all(dir)?;
        let id = ItemId::generate();
        let store = Self::at(dir.canonicalize()?, id);
        let config = StoreConfig::new(id, name).to_bytes();
        validate(&DocPath::config(), &config)?;
        let _lock = fsio::Lock::acquire(store.dir())?;
        let marker = fsio::file_path(store.dir(), Path::new("noted.toml"))?;
        if marker.try_exists()? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "directory already holds a store",
            )
            .into());
        }
        store.with_journal(|journal, file| {
            let path = DocPath::config();
            if journal.latest.contains_key(&path) {
                return Err(invalid(
                    &path,
                    "restore the missing marker of the existing store",
                ));
            }
            fsio::file_path(store.dir(), Path::new(".noted/index.json"))?;
            let workflow = fsio::file_path(store.dir(), Path::new("workflows/simple.toml"))?;
            let simple = Workflow::simple().to_bytes();
            match fsio::read_doc(&workflow)? {
                Some(existing) if existing != simple => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "simple workflow already exists",
                    )
                    .into());
                }
                None => fsio::write_atomic(&workflow, &simple)?,
                _ => (),
            }
            for subdir in ["items", "blobs"] {
                fsio::create_dir(store.dir(), Path::new(subdir))?;
            }
            let ignore = fsio::file_path(store.dir(), Path::new(".gitignore"))?;
            let mut bytes = fsio::optional(fs::read(&ignore))?.unwrap_or_default();
            if !bytes
                .split(|&b| b == b'\n')
                .any(|line| line.trim_ascii_end() == b".noted/")
            {
                if !bytes.is_empty() && !bytes.ends_with(b"\n") {
                    bytes.push(b'\n');
                }
                bytes.extend_from_slice(b".noted/\n");
                fsio::write_atomic(&ignore, &bytes)?;
            }
            // Exercise the cache, scans and journal before publishing the required marker.
            reconcile::run(&store, journal, file)?;
            let offset = file.stream_position()?;
            fsio::write_atomic(&marker, &config)?;
            if let Err(error) = journal.observe(file, &path, Some(Hash::of(&config)), ACTOR_FS) {
                // No other store writer can have appended under our lock. Roll back just our
                // failed append before withdrawing our marker. A process kill here instead
                // leaves a valid marker and open() reconciles it.
                file.set_len(offset)?;
                if let Some(own) = fsio::candidate(store.dir(), Path::new(path.as_str()))?
                    && fsio::read_doc(&own)?.as_ref() == Some(&config)
                {
                    fs::remove_file(&marker)?;
                }
                return Err(error.into());
            }
            Ok(())
        })?;
        Ok(store)
    }

    /// Opens the store in `dir` and runs [`Store::reconcile`].
    pub fn open(dir: &Path) -> Result<Store, StoreError> {
        Self::open_inner(dir, false)
    }

    /// Opens for a preview without initializing, recovering or reconciling device state.
    /// Subsequent calls must use read-only operations; this is an ordinary store handle.
    pub fn open_for_preview(dir: &Path) -> Result<Store, StoreError> {
        Self::open_inner(dir, true)
    }

    fn open_inner(dir: &Path, preview: bool) -> Result<Store, StoreError> {
        let root =
            fsio::optional(dir.canonicalize())?.ok_or_else(|| StoreError::NotAStore(dir.into()))?;
        let marker = Path::new("noted.toml");
        let missing = || StoreError::NotAStore(root.clone());
        if !fsio::candidate(&root, marker)?
            .ok_or_else(missing)?
            .try_exists()?
        {
            return Err(missing());
        }
        let _lock = if preview {
            fsio::Lock::acquire_existing(&root)?
        } else {
            Some(fsio::Lock::acquire(&root)?)
        };
        let marker = fsio::candidate(&root, marker)?.ok_or_else(missing)?;
        let config = parse_config(&fsio::read_doc(&marker)?.ok_or_else(missing)?)?;
        let store = Self::at(root, config.id);
        if preview {
            store.require_complete_operation()?;
            return Ok(store);
        }
        store.with_journal(|journal, file| {
            // Undo may have restored the marker that preceded an interrupted repair.
            store.config()?;
            operation::clean_inactive(&store)?;
            reconcile::run(&store, journal, file)
        })?;
        Ok(store)
    }

    /// The nearest ancestor of `start` that holds a `noted.toml`; see
    /// [`crate::config::find_store`].
    pub fn discover(start: &Path) -> Option<PathBuf> {
        crate::config::find_store(start)
    }

    fn at(dir: PathBuf, id: ItemId) -> Self {
        Self {
            inner: Arc::new(Inner {
                dir,
                id,
                journal: Default::default(),
            }),
        }
    }

    fn transaction<T>(
        &self,
        f: impl FnOnce(&mut Journal, &mut File) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let _lock = fsio::Lock::acquire(self.dir())?;
        self.with_journal(f)
    }

    fn require_complete_operation(&self) -> Result<(), StoreError> {
        if operation::pending(self)? {
            return Err(io::Error::other(
                "interrupted store operation needs recovery; open the store normally",
            )
            .into());
        }
        Ok(())
    }

    // Observe under the writer protocol without creating files or completing an intent.
    fn observe<T>(&self, read: impl FnOnce() -> Result<T, StoreError>) -> Result<T, StoreError> {
        let lock = fsio::Lock::acquire_existing(self.dir())?;
        self.require_complete_operation()?;
        let result = read()?;
        // On a never-opened store, the first writer creates this persistent lock before it
        // makes any changes. Refuse an observation that overlapped that initialization.
        if lock.is_none() && self.state_dir().join("lock").try_exists()? {
            return Err(io::Error::other("store changed during observation; retry").into());
        }
        Ok(result)
    }

    fn read_journal<T>(&self, read: impl FnOnce(&Journal) -> T) -> Result<T, StoreError> {
        let mut journal = self
            .inner
            .journal
            .lock()
            .map_err(|_| io::Error::other("journal mutex poisoned"))?;
        journal.refresh_read_only(self.dir())?;
        Ok(read(&journal))
    }

    /// The config and durable journal head for a feed reader, without recovery or repair.
    pub fn feed_info(&self) -> Result<(StoreConfig, u64), StoreError> {
        self.observe(|| Ok((self.config()?, self.read_journal(|j| j.head)?)))
    }

    /// A page of the durable feed, without recovering pending operations or repairing the journal.
    pub fn feed_changes(&self, since: u64, limit: usize) -> Result<ChangePage, StoreError> {
        self.observe(|| self.read_journal(|j| j.page(since, limit)))
    }

    /// Observes live hashes under the store lock without updating the cache or journal.
    pub fn preview_snapshot(&self) -> Result<PreviewSnapshot, StoreError> {
        self.observe(|| {
            let mut docs = BTreeMap::new();
            reconcile::visit_files(self.dir(), reconcile::Scope::AllDocs, |path, file| {
                docs.insert(path, fsio::hash_file(file)?);
                Ok(())
            })?;
            Ok(PreviewSnapshot {
                id: self.config()?.id,
                head: self.read_journal(|j| j.head)?,
                docs,
            })
        })
    }

    /// Refresh the journal under the caller's filesystem lock.
    fn with_journal<T>(
        &self,
        f: impl FnOnce(&mut Journal, &mut File) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut journal = self
            .inner
            .journal
            .lock()
            .map_err(|_| io::Error::other("journal mutex poisoned"))?;
        let mut file = journal.refresh(self.dir())?;
        operation::recover(self, &mut journal, &mut file)?;
        f(&mut journal, &mut file)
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
        let bytes = self
            .read(&DocPath::config())?
            .ok_or_else(|| StoreError::NotAStore(self.dir().into()))?;
        parse_config(&bytes.0)
    }

    /// The bytes and hash of a doc; `None` when it does not exist.
    pub fn read(&self, path: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, StoreError> {
        self.doc_reader(false)(path)
    }

    /// Reads live docs; a bulk reader reuses directory lookup positions for one plan.
    pub(crate) fn doc_reader(&self, bulk: bool) -> impl FnMut(&DocPath) -> DocRead + '_ {
        let mut names = fsio::ExactNames::for_bulk(bulk);
        move |path| {
            names
                .open(self.dir(), Path::new(path.as_str()))?
                .map(read_hashed_doc)
                .transpose()
        }
    }

    /// Streams the current hash of one exact doc, including an oversized doc.
    pub(crate) fn live_hash(&self, path: &DocPath) -> Result<Option<Hash>, StoreError> {
        Ok(fsio::open_exact(self.dir(), Path::new(path.as_str()))?
            .map(fsio::hash_file)
            .transpose()?)
    }

    /// Visits item files once in filesystem order, with each bounded read result and its hash.
    /// The callback runs under the store lock and must not call operations that take that lock.
    pub fn visit_items(
        &self,
        mut visit: impl FnMut(DocPath, Result<(Vec<u8>, Hash), StoreError>) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let _lock = fsio::Lock::acquire(self.dir())?;
        if operation::pending(self)? {
            self.with_journal(|_, _| Ok(()))?;
        }
        reconcile::visit_files(self.dir(), reconcile::Scope::Items, |path, file| {
            visit(path, read_hashed_doc(file))
        })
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
        self.mutate(path, Some(bytes), expect, actor)
    }

    /// Deletes a doc. `Expect::Absent` is refused as `Stale` when the doc exists.
    pub fn delete(
        &self,
        path: &DocPath,
        expect: Expect,
        actor: &str,
    ) -> Result<Change, StoreError> {
        self.mutate(path, None, expect, actor)
    }

    fn mutate(
        &self,
        path: &DocPath,
        bytes: Option<&[u8]>,
        expect: Expect,
        actor: &str,
    ) -> Result<Change, StoreError> {
        self.validate_mutation(path, bytes)?;
        self.transaction(|journal, file| {
            let checked = self.check_doc(
                path,
                expect,
                bytes.map(Hash::of),
                &mut fsio::ExactNames::default(),
            )?;
            self.check_schema(bytes.map(|b| (&checked, b)))?;
            checked.apply(self, journal, file, bytes, actor)
        })
    }

    fn validate_mutation(&self, path: &DocPath, bytes: Option<&[u8]>) -> Result<(), StoreError> {
        let config_id = match bytes {
            Some(b) => validate(path, b)?,
            None if path.kind() == DocKind::Config => {
                return Err(invalid(path, "the store marker cannot be deleted"));
            }
            None => None,
        };
        if config_id.is_some_and(|id| id != self.inner.id) {
            return Err(invalid(path, "store id cannot change"));
        }
        Ok(())
    }

    /// Private rename slot for a pull, exclusively owned by the holder of the sync lock.
    pub fn pull_stage(&self) -> PathBuf {
        self.state_dir().join("sync/inflight.install")
    }

    /// Receipt published after a checked pull write, before its journal append.
    pub fn pull_receipt(&self) -> PathBuf {
        self.state_dir().join("sync/inflight.applied")
    }

    /// Conditionally installs a staged pull (or moves a deleted doc into the empty slot).
    pub fn install_pull(
        &self,
        path: &DocPath,
        result: Option<Hash>,
        expect: Expect,
        actor: &str,
    ) -> Result<Change, StoreError> {
        let stage = self.pull_stage();
        let bytes = fsio::optional(File::open(&stage))?
            .map(fsio::read_bytes)
            .transpose()?;
        if bytes.as_deref().map(Hash::of) != result {
            return Err(invalid(path, "incorrect staged pull"));
        }
        self.validate_mutation(path, bytes.as_deref())?;
        self.transaction(|journal, file| {
            let checked = self.check_doc(path, expect, result, &mut fsio::ExactNames::default())?;
            self.check_schema(bytes.as_deref().map(|b| (&checked, b)))?;
            let change = checked.apply_with(self, journal, file, actor, |dest| {
                if let Some(hash) = result {
                    if let Some(parent) = dest.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::rename(&stage, dest)?;
                    fsio::write_atomic(&self.pull_receipt(), hash.as_bytes())
                } else {
                    fs::rename(dest, &stage)
                }
            })?;
            // A merge can already equal the local document. Complete its checked no-op
            // without replacing the inode or appending another journal entry.
            if let Some(hash) = result
                && checked.current == result
            {
                fs::remove_file(stage)?;
                fsio::write_atomic(&self.pull_receipt(), hash.as_bytes())?;
            }
            Ok(change)
        })
    }

    fn check_doc<'a>(
        &self,
        path: &'a DocPath,
        expect: Expect,
        write_hash: Option<Hash>,
        names: &mut fsio::ExactNames,
    ) -> Result<CheckedDoc<'a>, StoreError> {
        let dest = names.candidate(self.dir(), Path::new(path.as_str()))?;
        let existing = match &dest {
            Some(file) => fsio::optional(File::open(file))?,
            None => None,
        };
        let current = existing.as_ref().map(fsio::hash_file).transpose()?;
        let matches = match expect {
            Expect::Any => true,
            Expect::Absent => current.is_none(),
            Expect::Hash(h) => current == Some(h),
        };
        if !matches {
            return Err(StoreError::Stale {
                path: path.clone(),
                current,
            });
        }
        if write_hash.is_some() && dest.is_none() {
            return Err(invalid(
                path,
                "a differently spelled entry occupies this path",
            ));
        }
        let mut prior_schema = None;
        if path.kind() == DocKind::Config
            && write_hash.is_some()
            && let Some(mut marker) = existing
            && current != write_hash
        {
            // Validate the same marker descriptor that satisfied the hash precondition.
            marker.rewind()?;
            match fsio::read_bytes(marker) {
                Ok(bytes) => {
                    if StoreConfig::parse(&bytes).is_ok_and(|old| old.id != self.inner.id) {
                        return Err(invalid(path, "store id cannot change"));
                    }
                    prior_schema = declared_schema(&bytes);
                }
                // A damaged current config can still be repaired with validated bytes.
                Err(StoreError::TooLarge { .. }) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(CheckedDoc {
            path,
            dest,
            current,
            proposed: write_hash,
            prior_schema,
        })
    }

    /// Every doc with its hash, ordered by path.
    pub fn list(&self) -> Result<Vec<(DocPath, Hash)>, StoreError> {
        self.transaction(|_, _| {
            Ok(reconcile::scan(self)?
                .files
                .into_iter()
                .map(|(p, s)| (p, s.hash))
                .collect())
        })
    }

    /// The sequence number of the newest change; 0 for an empty journal.
    pub fn head_seq(&self) -> u64 {
        self.transaction(|journal, _| Ok(journal.head))
            .unwrap_or_else(|_| self.inner.journal.lock().map_or(0, |j| j.head))
    }

    /// The changes with `seq > seq`: per path only the newest, ordered by `seq`, at most
    /// `limit` (and at most [`crate::limits::MAX_CHANGE_PAGE`]).
    pub fn changes_since(&self, seq: u64, limit: usize) -> Result<ChangePage, StoreError> {
        self.transaction(|journal, _| Ok(journal.page(seq, limit)))
    }

    /// Compares every doc on disk with the newest journal entry for its path and journals the
    /// differences with the actor [`ACTOR_FS`].
    pub fn reconcile(&self) -> Result<Vec<Change>, StoreError> {
        self.transaction(|journal, file| reconcile::run(self, journal, file))
    }

    /// A channel that receives every change accepted from now on, by this process and, through
    /// the journal, by others. Starts the file watcher on first use.
    pub fn subscribe(&self) -> Receiver<Change> {
        let (tx, rx) = std::sync::mpsc::channel();
        if let Err(error) = self.transaction(|journal, _| {
            if !journal.watching {
                watch::start(self)?;
                journal.watching = true;
            }
            journal.subscribers.push(tx);
            Ok(())
        }) {
            tracing::warn!(%error, "could not subscribe to store changes");
        }
        rx
    }

    /// Stores a blob and returns its hash. Idempotent and atomic. Does not write the
    /// description doc.
    pub fn put_blob(&self, bytes: &[u8]) -> Result<Hash, StoreError> {
        use std::io::Write;
        let limit = crate::limits::MAX_BLOB_BYTES;
        if bytes.len() as u64 > limit {
            return Err(StoreError::TooLarge { limit });
        }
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
        let Some(mut file) = fsio::open_exact(self.dir(), &blobs::blob_path(h))? else {
            return Ok(None);
        };
        let limit = crate::limits::MAX_BLOB_BYTES;
        if file.metadata()?.len() > limit {
            return Err(StoreError::TooLarge { limit });
        }
        let found = fsio::hash_file(&file)?;
        if found != *h {
            return Err(StoreError::BlobMismatch {
                expected: *h,
                found,
            });
        }
        file.rewind()?;
        Ok(Some(file))
    }

    /// The description doc of a blob; `None` when there is none.
    pub fn blob_meta(&self, h: &Hash) -> Result<Option<BlobMeta>, StoreError> {
        let path = DocPath::blob_meta(h);
        self.read(&path)?
            .map(|(bytes, _)| parse_blob_meta(&path, &bytes))
            .transpose()
    }
}

struct CheckedDoc<'a> {
    prior_schema: Option<u32>,
    path: &'a DocPath,
    dest: Option<PathBuf>,
    current: Option<Hash>,
    proposed: Option<Hash>,
}

impl CheckedDoc<'_> {
    fn apply(
        &self,
        store: &Store,
        journal: &mut Journal,
        file: &mut File,
        bytes: Option<&[u8]>,
        actor: &str,
    ) -> Result<Change, StoreError> {
        self.apply_with(store, journal, file, actor, |dest| match bytes {
            Some(bytes) => fsio::write_atomic(dest, bytes),
            None => fs::remove_file(dest),
        })
    }

    fn apply_with(
        &self,
        store: &Store,
        journal: &mut Journal,
        file: &mut File,
        actor: &str,
        install: impl FnOnce(&Path) -> std::io::Result<()>,
    ) -> Result<Change, StoreError> {
        journal.observe(file, self.path, self.current, ACTOR_FS)?;
        if let Some(dest) = &self.dest
            && self.current != self.proposed
        {
            let record = (self.path.kind() == DocKind::Item)
                .then(|| operation::track_item(store, self.path))
                .transpose()?;
            install(dest)?;
            #[cfg(test)]
            crash_test::after_replace();
            journal.observe(file, self.path, self.proposed, actor)?;
            if let Some(record) = record {
                fs::remove_file(record)?;
            }
        }
        Ok(self.result(journal, actor))
    }

    fn result(&self, journal: &Journal, actor: &str) -> Change {
        journal
            .latest
            .get(self.path)
            .cloned()
            .unwrap_or_else(|| Change::new(0, self.path, None, actor))
    }
}

fn read_hashed_doc(file: File) -> Result<(Vec<u8>, Hash), StoreError> {
    let bytes = fsio::read_bytes(file)?;
    let hash = Hash::of(&bytes);
    Ok((bytes, hash))
}

fn parse_blob_meta(path: &DocPath, bytes: &[u8]) -> Result<BlobMeta, StoreError> {
    let meta = BlobMeta::parse(bytes).map_err(|e| invalid(path, e))?;
    if Some(meta.sha256) != path.blob_hash() {
        return Err(invalid(path, "sha256 must match the file name"));
    }
    Ok(meta)
}

fn invalid(path: &DocPath, reason: impl std::fmt::Display) -> StoreError {
    StoreError::Invalid {
        path: path.clone(),
        reason: reason.to_string(),
    }
}

// Even a marker whose other fields are damaged can declare a schema.
fn declared_schema(bytes: &[u8]) -> Option<u32> {
    #[derive(Deserialize)]
    struct Header {
        schema: u32,
    }
    let text = crate::workflow::utf8_text(bytes).ok()?;
    Some(toml::from_str::<Header>(text).ok()?.schema)
}

pub(crate) fn parse_config(bytes: &[u8]) -> Result<StoreConfig, StoreError> {
    StoreConfig::parse(bytes).map_err(|err| {
        if let Some(found) = declared_schema(bytes)
            && !(crate::config::MIN_SCHEMA..=crate::config::SCHEMA).contains(&found)
        {
            return StoreError::Schema { found };
        }
        invalid(&DocPath::config(), err)
    })
}

/// Validate incoming bytes and return the store identity to check for a config replacement.
fn validate(path: &DocPath, bytes: &[u8]) -> Result<Option<ItemId>, StoreError> {
    if bytes.len() as u64 > MAX_DOC_BYTES {
        return Err(StoreError::TooLarge {
            limit: MAX_DOC_BYTES,
        });
    }
    match path.kind() {
        DocKind::Config => {
            let config = StoreConfig::parse(bytes).map_err(|e| invalid(path, e))?;
            return Ok(Some(config.id));
        }
        DocKind::Workflow => {
            Workflow::parse(bytes).map_err(|e| invalid(path, e))?;
        }
        DocKind::Item => {
            let item = Item::parse(bytes).map_err(|e| invalid(path, e))?;
            if Some(item.id) != path.item_id() {
                return Err(invalid(path, "id must match the file name"));
            }
            if let Some(problem) = item.validate().first() {
                return Err(invalid(path, problem));
            }
        }
        // Readers skip unknown or unreadable records. Transport must preserve them.
        DocKind::Events => (),
        DocKind::BlobMeta => {
            parse_blob_meta(path, bytes)?;
        }
    }
    Ok(None)
}

// v1.3 adapter: WP-172b replaces this stand-in for the classifier's first level-3 key and
// removes the constant, the function and the line of `required_schema` that calls it.
// Debug builds only, so that tests of every crate reach it and no release build does.
//
// It is keyed on a path and never on content, so that no text typed into a field of any front
// end and no doc that an honest device syncs is of level 3 before WP-172b. The path is the item
// `0000000000TESTSCHEMA300000`: `ItemId::generate` makes an id from the clock and 80 random
// bits, so it would need a clock before 1970 and then one draw in 2^80, and no op or front end
// takes an item id from a person to create one. Only a doc that somebody places at that path by
// hand (or puts to a server) in a debug build is of level 3.
#[cfg(debug_assertions)]
const TEST_LEVEL_3: &str = "items/0000000000TESTSCHEMA300000.md";

#[cfg(debug_assertions)]
fn test_level_3(path: &DocPath) -> bool {
    path.as_str() == TEST_LEVEL_3
}

/// The lowest schema that can hold the document: its level, from 1 to [`crate::config::SCHEMA`].
pub fn required_schema(path: &DocPath, bytes: &[u8]) -> u32 {
    use crate::config::MIN_SCHEMA;
    if bytes.len() as u64 > MAX_DOC_BYTES {
        return MIN_SCHEMA;
    }
    #[cfg(debug_assertions)]
    if test_level_3(path) {
        return 3;
    }
    let table = || {
        crate::workflow::utf8_text(bytes)
            .ok()?
            .parse::<toml::Table>()
            .ok()
    };
    let needs_two = match path.kind() {
        DocKind::Config => StoreConfig::parse(bytes).is_ok_and(|config| {
            config.needs_schema_2()
                || table().is_some_and(|t| t.contains_key("board") || t.contains_key("labels"))
        }),
        DocKind::Workflow => Workflow::parse(bytes).is_ok_and(|workflow| {
            workflow.needs_schema_2()
                || table().is_some_and(|t| {
                    t.get("stages")
                        .and_then(toml::Value::as_array)
                        .is_some_and(|stages| {
                            stages.iter().any(|stage| stage.get("needs").is_some())
                        })
                })
        }),
        DocKind::Item => {
            std::str::from_utf8(bytes)
                .ok()
                .and_then(|s| crate::frontmatter::split(s).ok())
                .is_some_and(|(front, _)| {
                    ["needs", "file", "\"\"\"", "'''", "\\"]
                        .iter()
                        .any(|s| front.contains(s))
                })
                && Item::parse(bytes).is_ok_and(|item| item.needs_schema_2())
        }
        DocKind::Events | DocKind::BlobMeta => false,
    };
    if needs_two { 2 } else { MIN_SCHEMA }
}
impl Store {
    // Called after all preconditions hold, before staging any mutations, under the writer lock.
    fn check_schema<'a>(
        &self,
        writes: impl IntoIterator<Item = (&'a CheckedDoc<'a>, &'a [u8])>,
    ) -> Result<(), StoreError> {
        let mut proposed = None;
        let mut above_first = Vec::new();
        for (doc, bytes) in writes {
            if doc.path.kind() == DocKind::Config {
                let to = parse_config(bytes)?.schema;
                if let Some(from) = doc.prior_schema
                    && from > to
                {
                    return Err(StoreError::SchemaDown { from, to });
                }
                proposed = Some(to);
            }
            let needs = required_schema(doc.path, bytes);
            if needs > crate::config::MIN_SCHEMA {
                above_first.push((doc.path, needs));
            }
        }
        if !above_first.is_empty() {
            let states = match proposed {
                Some(to) => to,
                None => self.config()?.schema,
            };
            if let Some((path, needs)) = above_first.into_iter().find(|(_, needs)| *needs > states)
            {
                return Err(StoreError::NeedsSchema {
                    path: path.clone(),
                    needs,
                    states,
                });
            }
        }
        Ok(())
    }

    /// Documents requiring a higher schema than the store declares.
    pub fn inconsistent_docs(&self) -> Result<Vec<(DocPath, Hash)>, StoreError> {
        Ok(self
            .inconsistent_levels()?
            .into_iter()
            .map(|(path, hash, _)| (path, hash))
            .collect())
    }

    /// The same documents with the schema level each of them needs (`required_schema`).
    pub fn inconsistent_levels(&self) -> Result<Vec<(DocPath, Hash, u32)>, StoreError> {
        self.observe(|| {
            let marker = DocPath::config();
            let (bytes, hash) = self
                .read(&marker)?
                .ok_or_else(|| StoreError::NotAStore(self.dir().into()))?;
            let schema = parse_config(&bytes)?.schema;
            let mut docs = BTreeMap::new();
            if schema < crate::config::SCHEMA {
                let needs = required_schema(&marker, &bytes);
                if needs > schema {
                    docs.insert(marker, (hash, needs));
                }
                reconcile::visit_files(self.dir(), reconcile::Scope::AllDocs, |path, file| {
                    if matches!(path.kind(), DocKind::Workflow | DocKind::Item) {
                        match fsio::read_bytes(file) {
                            Ok(bytes) => {
                                let needs = required_schema(&path, &bytes);
                                if needs > schema {
                                    docs.insert(path, (Hash::of(&bytes), needs));
                                }
                            }
                            Err(StoreError::TooLarge { .. }) => (),
                            Err(error) => return Err(error),
                        }
                    }
                    Ok(())
                })?;
            }
            Ok(docs
                .into_iter()
                .map(|(path, (hash, needs))| (path, hash, needs))
                .collect())
        })
    }
}

#[cfg(test)]
mod reader_tests {
    use super::*;

    #[test]
    fn plan_reader_observes_exact_live_logs_and_enforces_the_read_limit() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let path = DocPath::events(&ItemId::generate());
        let file = store.dir().join(path.as_str());
        let journal = store.state_dir().join("changes.jsonl");
        let before = fs::read(&journal).unwrap();
        let mut read = store.doc_reader(true);
        assert_eq!(read(&path).unwrap(), None);
        assert_eq!(store.live_hash(&path).unwrap(), None);
        for bytes in [b"first\xff".as_slice(), b"other\0"] {
            fsio::write_atomic(&file, bytes).unwrap();
            assert_eq!(read(&path).unwrap(), Some((bytes.into(), Hash::of(bytes))));
            assert_eq!(store.live_hash(&path).unwrap(), Some(Hash::of(bytes)));
        }
        fs::rename(&file, file.with_extension("JSONL")).unwrap();
        assert_eq!(read(&path).unwrap(), None);
        assert_eq!(store.live_hash(&path).unwrap(), None);
        fs::remove_file(file.with_extension("JSONL")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&journal, &file).unwrap();
            assert!(matches!(read(&path), Err(StoreError::Io(_))));
            assert!(matches!(store.live_hash(&path), Err(StoreError::Io(_))));
            fs::remove_file(&file).unwrap();
        }
        File::create(&file)
            .unwrap()
            .set_len(MAX_DOC_BYTES + 1)
            .unwrap();
        assert!(matches!(
            read(&path),
            Err(StoreError::TooLarge {
                limit: MAX_DOC_BYTES
            })
        ));
        assert_eq!(fs::read(&journal).unwrap(), before);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn one_plan_reads_many_existing_logs_with_one_items_scan() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let paths: Vec<_> = (0..128)
            .map(|n| DocPath::events(&ItemId::from_parts(0, n)))
            .collect();
        for path in &paths {
            fs::write(store.dir().join(path.as_str()), path.as_str()).unwrap();
        }
        let scans = fsio::lookup_scans::measure(|| {
            let mut read = store.doc_reader(true);
            for path in &paths {
                let bytes = path.as_str().as_bytes();
                assert_eq!(read(path).unwrap(), Some((bytes.into(), Hash::of(bytes))));
            }
        });
        assert_eq!(scans.get(&store.dir().join("items")), Some(&1));
    }
}
