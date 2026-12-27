//! The sync loop: pull, merge, push, repeat on a stale push (§7.2).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use noted_core::config::{self, BlobPolicy, StoreConfig};
use noted_core::store::{PreviewSnapshot, required_schema};
use noted_core::{
    BlobMeta, DocKind, DocPath, Expect, Hash, Item, ItemId, Store, StoreError, Workflow, limits,
    merge3, proto,
};
use serde::{Deserialize, Serialize};

use crate::conflicts::Parked;
use crate::remote::{Remote, RemoteError, protocol};
use crate::state::{self, DocState, SyncState, invalid};

mod checkpoint;
mod waiting;
pub(crate) use checkpoint::ensure_park_complete;
use checkpoint::{Checkpoint, Step};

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
    /// Store-relative locations of recovery copies retained or used by this run.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub recovery: BTreeSet<PathBuf>,
    /// The number of pull-and-push rounds.
    pub rounds: u32,
    /// Local/base differences, still-applicable unacknowledged writes, and last-round stale pushes.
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
    /// Docs with local/base differences or still-applicable unacknowledged writes.
    pub pending: Vec<DocPath>,
    /// The parked conflicts, oldest first.
    pub parked: Vec<Parked>,
}

/// Why a sync call failed. What was done before the failure stays done; running `sync` again
/// continues from the hashes on disk.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    /// A document needs a newer schema than its store declares.
    #[error("{}", {
        let side = if *.server { "server" } else { "local" };
        if *.needs > 2 && *.server {
            format!("{path} needs schema {needs}; the {side} store needs a version of noted that has repositories before `noted doctor --fix` can raise it")
        } else {
            format!("{path} needs schema {needs}; run `noted doctor --fix` on the {side} store")
        }
    })]
    Inconsistent {
        /// The doc.
        path: DocPath,
        /// The lowest schema that can hold it.
        needs: u32,
        /// Whether the server's store is the inconsistent one.
        server: bool,
    },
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
    /// The peers' protocol or schema versions are incompatible.
    #[error("{}", if *what == "server schema" {
        format!("the local store has schema {found}; the server supports up to {supported}; update the server")
    } else {
        format!("the server uses {what} {found}; this version of noted supports up to {supported}")
    })]
    Unsupported {
        /// `protocol`, `schema`, or `server schema` for insufficient server capacity.
        what: &'static str,
        /// The incompatible version.
        found: u32,
        /// The highest value the receiving peer supports.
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
    let _lock = state::lock(store)?;
    let info = remote.info()?;
    let snapshot = opts.dry_run.then(|| store.preview_snapshot()).transpose()?;
    let marker_path = DocPath::config();
    let (bytes, _) = read_local(store, snapshot.as_ref(), &marker_path)?
        .ok_or_else(|| doc_error(&marker_path, "missing store marker"))?;
    let config = StoreConfig::parse(&bytes).map_err(|e| doc_error(&marker_path, e))?;
    check_info(&info, Some((config.id, config.schema)))?;
    if !opts.dry_run {
        Checkpoint::finish_clear(store)?;
    }
    if config.schema < config::SCHEMA {
        check_consistency(store)?;
    }
    let url = crate::remote::base_url(remote.url())?;
    let mut state = SyncState::load(store)?.unwrap_or_else(|| SyncState {
        schema: 1,
        remote: url.clone(),
        store_id: info.store_id,
        last_seq: 0,
        last_sync: None,
        docs: BTreeMap::new(),
    });
    check_info(&info, Some((state.store_id, config.schema)))?;
    let marker = store.state_dir().join("sync/rescan");
    let rescan = marker.try_exists()? || state.remote != url || info.seq < state.last_seq;
    if rescan && !opts.dry_run {
        // Neither a newly saved per-doc base nor a growing rebuilt head may hide an
        // interrupted rescan. The marker is retired only after committing its new cursor.
        noted_core::store::fsio::write_atomic(&marker, b"")?;
    }
    state.remote = url;
    let mut run = Run {
        snapshot,
        store,
        remote,
        opts,
        state,
        waiting: waiting::load(store)?,
        projected: BTreeMap::new(),
        bases: BTreeMap::new(),
        report: SyncReport {
            dry_run: opts.dry_run,
            ..Default::default()
        },
    };
    if rescan {
        run.invalidate_positions()?;
    }
    run.recover((!rescan).then_some(info.seq))?;
    if info.schema > config::MIN_SCHEMA && info.schema > run.local_schema()? {
        run.take_marker()?;
    }
    let mut marker_confirmed = false;
    for round in 1..=limits::MAX_SYNC_ROUNDS {
        run.report.rounds = round;
        let rebuilding = rescan && round == 1;
        let seq = run.pull(rebuilding)?;
        // A push is relative to this completed pull, including when it completed a rescan.
        if seq != run.state.last_seq || rebuilding {
            run.state.last_seq = seq;
            run.save()?;
        }
        if rebuilding {
            run.finish_rescan()?;
            if !opts.dry_run {
                std::fs::remove_file(&marker)?;
            }
        }
        run.report.pending.clear();
        let planned = run.local_hashes()?;
        marker_confirmed = run.push(&planned, info.max_schema)?;
        // A 412 on the marker needs another round. Drift of the local marker
        // stops here, even if a previous dependent push also got a 412.
        if run.report.pending.is_empty()
            || (!marker_confirmed && !run.report.pending.contains(&DocPath::config()))
        {
            break;
        }
    }
    if marker_confirmed && !opts.dry_run && opts.blobs == BlobPolicy::Eager {
        run.fetch_blobs(info.max_schema)?;
    }
    let mut remaining = differences(&run.local_hashes()?, Some(&run.state));
    remaining.extend(run.report.pending.drain(..));
    remaining.extend(waiting::pending(&run.waiting, Some(&run.state)).cloned());
    run.report.pending = remaining.into_iter().collect();
    if let Some(snapshot) = &run.snapshot {
        if *snapshot != store.preview_snapshot()? {
            return Err(std::io::Error::other("local store changed during preview; retry").into());
        }
    } else {
        run.state.last_sync = Some(jiff::Timestamp::now());
        run.save()?;
    }
    Ok(run.report)
}

/// The sync state of the store. Contacts no server.
pub fn status(store: &Store) -> Result<SyncStatus, SyncError> {
    let _lock = state::lock(store)?;
    let remote = match crate::remote::open_remote(store) {
        Ok(remote) => Some(remote.url().to_owned()),
        Err(SyncError::NoRemote) => None,
        Err(error) => return Err(error),
    };
    let state = SyncState::load(store)?;
    let local = store.list()?.into_iter().collect();
    let mut pending = differences(&local, state.as_ref());
    pending.extend(waiting::pending(&waiting::load(store)?, state.as_ref()).cloned());
    if let Some(path) = checkpoint::unacknowledged_path(store)? {
        pending.insert(path);
    }
    Ok(SyncStatus {
        remote,
        last_sync: state.as_ref().and_then(|s| s.last_sync),
        last_seq: state.map_or(0, |s| s.last_seq),
        pending: pending.into_iter().collect(),
        parked: crate::conflicts::list(store)?,
    })
}

pub(crate) fn check_info(
    info: &proto::Info,
    local: Option<(ItemId, u32)>,
) -> Result<(), SyncError> {
    if info.protocol != proto::PROTOCOL {
        return Err(SyncError::Unsupported {
            what: "protocol",
            found: info.protocol,
            supported: proto::PROTOCOL,
        });
    }
    if !(config::MIN_SCHEMA..=config::SCHEMA).contains(&info.schema) {
        return Err(SyncError::Unsupported {
            what: "schema",
            found: info.schema,
            supported: config::SCHEMA,
        });
    }
    if let Some((id, schema)) = local {
        if info.store_id != id {
            return Err(SyncError::WrongStore {
                local: id,
                remote: info.store_id,
            });
        }
        check_capacity(schema, info.max_schema)?;
    }
    Ok(())
}

fn check_capacity(schema: u32, supported: u32) -> Result<(), SyncError> {
    if schema > supported {
        return Err(SyncError::Unsupported {
            what: "server schema",
            found: schema,
            supported,
        });
    }
    Ok(())
}

fn check_consistency(store: &Store) -> Result<(), SyncError> {
    if let Some((path, _, needs)) = store.inconsistent_levels()?.into_iter().next() {
        return Err(SyncError::Inconsistent {
            path,
            needs,
            server: false,
        });
    }
    Ok(())
}

fn doc_error(path: &DocPath, reason: impl ToString) -> SyncError {
    StoreError::Invalid {
        path: path.clone(),
        reason: reason.to_string(),
    }
    .into()
}

fn marker_schema(bytes: &[u8]) -> Result<u32, SyncError> {
    Ok(StoreConfig::parse(bytes)
        .map_err(|e| doc_error(&DocPath::config(), e))?
        .schema)
}

// A structural merge can drop an empty schema-2 table. Judge the server's
// marker by its own bytes before the merge or any adoption of its base.
fn server_marker_schema(bytes: &[u8]) -> Result<u32, SyncError> {
    let schema = marker_schema(bytes)?;
    let path = DocPath::config();
    let needs = required_schema(&path, bytes);
    if needs > schema {
        return Err(SyncError::Inconsistent {
            path,
            needs,
            server: true,
        });
    }
    Ok(schema)
}

fn transfer_error(path: &DocPath, error: RemoteError) -> SyncError {
    match error {
        RemoteError::Rejected {
            status,
            code,
            message,
        } => RemoteError::Rejected {
            status,
            code,
            message: format!("{path}: {message}"),
        }
        .into(),
        RemoteError::Protocol(message) => protocol(format!("{path}: {message}")).into(),
        RemoteError::Io(e) => {
            RemoteError::Io(std::io::Error::new(e.kind(), format!("{path}: {e}"))).into()
        }
        other => other.into(),
    }
}

// Reconciled files, including both sides of a merge, must pass the same typed readers and
// filename checks as Store::write. The original bytes, never reserialized values, travel.
pub(crate) fn validate(path: &DocPath, bytes: &[u8], store_id: ItemId) -> Result<(), SyncError> {
    let err = |e| doc_error(path, e);
    if bytes.len() as u64 > limits::MAX_DOC_BYTES {
        return Err(doc_error(path, "exceeds document size limit"));
    }
    match path.kind() {
        DocKind::Config => {
            let id = StoreConfig::parse(bytes).map_err(err)?.id;
            if id != store_id {
                return Err(SyncError::WrongStore {
                    local: store_id,
                    remote: id,
                });
            }
        }
        DocKind::Workflow => {
            Workflow::parse(bytes).map_err(err)?;
        }
        DocKind::Item => {
            let item = Item::parse(bytes).map_err(err)?;
            if Some(item.id) != path.item_id() {
                return Err(doc_error(path, "id must match the file name"));
            }
            if let Some(problem) = item.validate().first() {
                return Err(doc_error(path, problem));
            }
        }
        DocKind::BlobMeta => {
            let meta = BlobMeta::parse(bytes).map_err(err)?;
            if Some(meta.sha256) != path.blob_hash() {
                return Err(doc_error(path, "blob hash must match the file name"));
            }
        }
        DocKind::Events => (),
    }
    Ok(())
}

type Doc = Option<(Vec<u8>, Hash)>;

fn hash(doc: &Doc) -> Option<Hash> {
    doc.as_ref().map(|(_, h)| *h)
}

fn read_local(
    store: &Store,
    snapshot: Option<&PreviewSnapshot>,
    path: &DocPath,
) -> Result<Doc, SyncError> {
    let doc = store.read(path).map_err(|e| doc_error(path, e))?;
    if snapshot.is_some_and(|s| s.docs.get(path).copied() != hash(&doc)) {
        return Err(doc_error(path, "local file changed during preview; retry"));
    }
    Ok(doc)
}

fn inconsistent(attempts: &mut BTreeMap<DocPath, u32>, p: &DocPath) -> Result<(), SyncError> {
    let count = attempts.entry(p.clone()).or_default();
    *count += 1;
    if *count >= limits::MAX_SYNC_ROUNDS {
        return Err(protocol(format!(
            "{p}: document repeatedly differs from the change feed"
        ))
        .into());
    }
    Ok(())
}

fn differences(local: &BTreeMap<DocPath, Hash>, state: Option<&SyncState>) -> BTreeSet<DocPath> {
    let Some(state) = state else {
        return local.keys().cloned().collect();
    };
    let mut pending: BTreeSet<_> = local
        .iter()
        .filter(|(p, h)| state.docs.get(*p).map(|b| b.hash) != Some(**h))
        .map(|(p, _)| p.clone())
        .collect();
    pending.extend(
        state
            .docs
            .keys()
            .filter(|p| !local.contains_key(*p))
            .cloned(),
    );
    pending
}

fn read_remote(remote: &dyn Remote, path: &DocPath) -> Result<Doc, SyncError> {
    let doc = remote.get_doc(path).map_err(|e| transfer_error(path, e))?;
    if let Some((bytes, h)) = &doc {
        if bytes.len() as u64 > limits::MAX_DOC_BYTES {
            return Err(doc_error(path, "exceeds document size limit"));
        }
        if Hash::of(bytes) != *h {
            return Err(doc_error(path, "remote bytes do not match their hash"));
        }
    }
    Ok(doc)
}

pub(crate) fn fetch(remote: &dyn Remote, path: &DocPath, id: ItemId) -> Result<Doc, SyncError> {
    let doc = read_remote(remote, path)?;
    if let Some((bytes, _)) = &doc {
        validate(path, bytes, id)?;
    } else if path.kind() == DocKind::Config {
        return Err(doc_error(path, "server marker is missing"));
    }
    Ok(doc)
}

struct Run<'a> {
    snapshot: Option<noted_core::store::PreviewSnapshot>,
    store: &'a Store,
    remote: &'a dyn Remote,
    opts: &'a SyncOptions,
    state: SyncState,
    waiting: waiting::Waiting,
    // Only dry runs retain projected bytes. A subsequent page or push sees the simulated writes.
    projected: BTreeMap<DocPath, Doc>,
    bases: BTreeMap<DocPath, Option<Vec<u8>>>,
    report: SyncReport,
}

impl Run<'_> {
    fn save(&self) -> Result<(), SyncError> {
        if !self.opts.dry_run {
            self.state.save_locked(self.store)?;
        }
        Ok(())
    }

    fn local(&self, p: &DocPath) -> Result<Doc, SyncError> {
        if let Some(doc) = self.projected.get(p) {
            return Ok(doc.clone());
        }
        read_local(self.store, self.snapshot.as_ref(), p)
    }

    fn local_schema(&self) -> Result<u32, SyncError> {
        let p = DocPath::config();
        let (bytes, _) = self
            .local(&p)?
            .ok_or_else(|| doc_error(&p, "missing store marker"))?;
        marker_schema(&bytes)
    }

    fn base_hash(&self, p: &DocPath) -> Option<Hash> {
        self.state.docs.get(p).map(|b| b.hash)
    }

    fn base_bytes(&self, p: &DocPath) -> Result<Option<Vec<u8>>, SyncError> {
        let Some(expected) = self.base_hash(p) else {
            return Ok(None);
        };
        let bytes = match self.bases.get(p) {
            Some(b) => b.clone(),
            None => state::read_base(self.store, p)?,
        };
        if bytes.as_deref().map(Hash::of) != Some(expected) {
            return Err(invalid(
                Path::new(p.as_str()),
                "missing or incorrect sync base",
            ));
        }
        Ok(bytes)
    }

    fn adopt(&mut self, p: &DocPath, bytes: Option<&[u8]>) -> Result<(), SyncError> {
        if self.opts.dry_run {
            self.bases.insert(p.clone(), bytes.map(<[u8]>::to_vec));
        } else {
            state::write_base_locked(self.store, p, bytes)?;
        }
        checkpoint::check(checkpoint::Point::Base)?;
        self.set_base_hash(p, bytes.map(Hash::of));
        self.save()?;
        checkpoint::check(checkpoint::Point::State)?;
        self.settled(p, bytes.map(Hash::of))?;
        if !self.opts.dry_run && p.kind() == DocKind::Events && bytes.is_some() {
            // A new confirmed log supersedes any candidate for automatic revival.
            // Its content-addressed recovery versions remain available.
            state::optional(std::fs::remove_file(
                self.store
                    .dir()
                    .join(self.deleted_history_dir(p))
                    .join("latest.json"),
            ))?;
        }
        Ok(())
    }

    fn set_base_hash(&mut self, p: &DocPath, h: Option<Hash>) {
        if let Some(hash) = h {
            self.state.docs.insert(p.clone(), DocState { hash });
        } else {
            self.state.docs.remove(p);
        }
    }

    fn record(&mut self, p: &DocPath, kind: ActionKind) {
        match kind {
            ActionKind::Pulled | ActionKind::DeletedLocal => self.report.pulled += 1,
            ActionKind::Merged | ActionKind::Parked => self.report.merged += 1,
            ActionKind::Pushed | ActionKind::DeletedRemote => self.report.pushed += 1,
        }
        self.report.actions.push(SyncAction {
            path: p.clone(),
            kind,
        });
    }

    fn changes_after(&self, since: u64) -> Result<proto::ChangePage, SyncError> {
        let page = self.remote.changes(since, limits::MAX_CHANGE_PAGE)?;
        if page.changes.len() > limits::MAX_CHANGE_PAGE || (page.more && page.changes.is_empty()) {
            return Err(protocol("invalid change page").into());
        }
        let mut seq = since;
        for change in &page.changes {
            if change.seq <= seq {
                return Err(protocol("invalid sequence in change page").into());
            }
            seq = change.seq;
        }
        if seq != page.seq {
            return Err(protocol("invalid page cursor").into());
        }
        Ok(page)
    }

    fn pull(&mut self, rescan: bool) -> Result<u64, SyncError> {
        let mut cursor = if rescan { 0 } else { self.state.last_seq };
        let mut unseen: BTreeSet<_> = if rescan {
            self.state.docs.keys().cloned().collect()
        } else {
            BTreeSet::new()
        };
        let mut mismatches = BTreeMap::new();
        // An event tombstone can precede the item decision, even by a page (or the
        // rebuilt feed may have neither tombstone). Never save a cursor past deferred work.
        let mut log_deletes = BTreeMap::new();
        'feed: loop {
            let page = self.changes_after(cursor)?;
            for change in &page.changes {
                if change.path.kind() == DocKind::Events && change.hash.is_none() {
                    log_deletes.insert(change.path.clone(), Some(change.seq));
                } else if !self.pull_path(&change.path, change.hash, Some(change.seq))? {
                    inconsistent(&mut mismatches, &change.path)?;
                    continue 'feed;
                } else {
                    log_deletes.remove(&change.path);
                }
                mismatches.remove(&change.path);
                unseen.remove(&change.path);
                cursor = change.seq;
            }
            if !page.more {
                // A disposable journal no longer has tombstones for all the saved bases.
                // Confirm each such absence against the live document endpoint. A concurrent
                // recreation has to appear in the feed before its bytes can become a base.
                while let Some(p) = unseen.pop_first() {
                    if p.kind() == DocKind::Events {
                        log_deletes.insert(p, None);
                        continue;
                    }
                    if !self.pull_path(&p, None, None)? {
                        inconsistent(&mut mismatches, &p)?;
                        unseen.insert(p);
                        continue 'feed;
                    }
                    mismatches.remove(&p);
                }
                while let Some((p, seq)) = log_deletes.pop_first() {
                    if !self.pull_path(&p, None, seq)? {
                        inconsistent(&mut mismatches, &p)?;
                        log_deletes.insert(p, seq);
                        continue 'feed;
                    }
                    mismatches.remove(&p);
                }
                if let Some(p) = mismatches.keys().next() {
                    return Err(
                        protocol(format!("{p}: missing revision after inconsistent GET")).into(),
                    );
                }
                return Ok(cursor);
            }
            if !rescan && mismatches.is_empty() && log_deletes.is_empty() {
                self.state.last_seq = cursor;
                self.save()?;
            }
        }
    }

    fn pull_path(
        &mut self,
        p: &DocPath,
        advertised: Option<Hash>,
        seq: Option<u64>,
    ) -> Result<bool, SyncError> {
        let base = self.base_hash(p);
        if advertised == base {
            if p.kind() == DocKind::Config
                && let Some(bytes) = self.base_bytes(p)?
            {
                server_marker_schema(&bytes)?;
            }
            return Ok(true);
        }
        let first = self.local(p)?;
        let remote = if advertised.is_some() && advertised == hash(&first) {
            first
        } else {
            read_remote(self.remote, p)?
        };
        let r = hash(&remote);
        if r != advertised {
            return Ok(false);
        }
        let bytes = remote.as_ref().map(|(b, _)| b.as_slice());
        if let Some(b) = bytes {
            validate(p, b, self.state.store_id)?;
            if p.kind() == DocKind::Config {
                server_marker_schema(b)?;
            }
        } else if p.kind() == DocKind::Config {
            return Err(doc_error(p, "cannot delete store marker"));
        }
        self.take_revision(p, bytes, r, seq)?;
        Ok(true)
    }

    // The prerequisite is a live GET, not a feed acknowledgement. Return the
    // server's schema even when the table keeps a different working marker.
    fn take_marker(&mut self) -> Result<u32, SyncError> {
        let p = DocPath::config();
        let (bytes, hash) = fetch(self.remote, &p, self.state.store_id)?
            .ok_or_else(|| doc_error(&p, "server marker is missing"))?;
        let schema = server_marker_schema(&bytes)?;
        if Some(hash) != self.base_hash(&p) {
            let seq = if let Some(since) = self.confirmation_cursor(&p, Some(hash)) {
                // An early GET matching an outstanding PUT cannot acknowledge it,
                // or overwrite a later local reversion. Use the same journal evidence
                // as ordinary pull, without consuming any of the intervening changes.
                let Some(seq) = self.marker_revision(since.max(self.state.last_seq), hash)? else {
                    return Ok(schema);
                };
                Some(seq)
            } else {
                None
            };
            self.take_revision(&p, Some(&bytes), Some(hash), seq)?;
        }
        Ok(schema)
    }

    fn marker_revision(&self, mut since: u64, hash: Hash) -> Result<Option<u64>, SyncError> {
        loop {
            let page = self.changes_after(since)?;
            if let Some(change) = page
                .changes
                .iter()
                .find(|c| c.path.kind() == DocKind::Config)
            {
                return Ok((change.hash == Some(hash)).then_some(change.seq));
            }
            if !page.more {
                return Ok(None);
            }
            since = page.seq;
        }
    }

    fn take_revision(
        &mut self,
        p: &DocPath,
        bytes: Option<&[u8]>,
        r: Option<Hash>,
        seq: Option<u64>,
    ) -> Result<(), SyncError> {
        let first = self.apply_revision(p, bytes, r, seq);
        let Err(SyncError::Store(StoreError::NeedsSchema { .. })) = first else {
            return first;
        };
        let fetched = bytes.ok_or_else(|| doc_error(p, "schema refusal for a deletion"))?;
        let (server_schema, refusal) = if p.kind() == DocKind::Config {
            (marker_schema(fetched)?, first)
        } else {
            let schema = self.take_marker()?;
            (schema, self.apply_revision(p, bytes, r, seq))
        };
        if matches!(
            refusal,
            Err(SyncError::Store(StoreError::NeedsSchema { .. }))
        ) {
            let needs = required_schema(p, fetched);
            if needs > server_schema {
                return Err(SyncError::Inconsistent {
                    path: p.clone(),
                    needs,
                    server: true,
                });
            }
            self.check_working_consistency()?;
        }
        refusal
    }

    fn check_working_consistency(&self) -> Result<(), SyncError> {
        if self.projected.is_empty() {
            return check_consistency(self.store);
        }
        let schema = self.local_schema()?;
        if schema < config::SCHEMA {
            let mut paths: BTreeMap<_, _> = self
                .store
                .inconsistent_levels()?
                .into_iter()
                .map(|(path, _, needs)| (path, needs))
                .collect();
            for (path, doc) in &self.projected {
                paths.remove(path);
                if let Some((b, _)) = doc {
                    let needs = required_schema(path, b);
                    if needs > schema {
                        paths.insert(path.clone(), needs);
                    }
                }
            }
            if let Some((path, needs)) = paths.pop_first() {
                return Err(SyncError::Inconsistent {
                    path,
                    needs,
                    server: false,
                });
            }
        }
        Ok(())
    }

    fn preflight(&self, p: &DocPath, local: &Doc, bytes: &[u8]) -> Result<(), SyncError> {
        let required = required_schema(p, bytes);
        let schema = if p.kind() == DocKind::Config {
            let to = marker_schema(bytes)?;
            if let Some((prior, _)) = local {
                let from = marker_schema(prior)?;
                if from > to {
                    return Err(StoreError::SchemaDown { from, to }.into());
                }
            }
            to
        } else if required > config::MIN_SCHEMA {
            self.local_schema()?
        } else {
            return Ok(());
        };
        if required > schema {
            return Err(StoreError::NeedsSchema {
                path: p.clone(),
                needs: required,
                states: schema,
            }
            .into());
        }
        Ok(())
    }

    fn apply_revision(
        &mut self,
        p: &DocPath,
        bytes: Option<&[u8]>,
        r: Option<Hash>,
        seq: Option<u64>,
    ) -> Result<(), SyncError> {
        let base = self.base_hash(p);
        if self.observe_attempt(p, seq, r, bytes)? {
            // The server journal now contains the attempted version. Only move the base:
            // even an exact local reversion to the old base represents a subsequent edit.
            self.commit_base(p, bytes)?;
            return Ok(());
        }
        loop {
            // Read after GET; the conditional local write below also protects the remainder of planning.
            let local = self.local(p)?;
            let l = hash(&local);
            if let Some((b, _)) = &local {
                validate(p, b, self.state.store_id)?;
            }
            let attached_log_delete = r.is_none() && self.log_of_surviving_item(p)?;
            if attached_log_delete {
                // The deleting client may be an older one with no recovery copy. Keep
                // and report this clone's exact versions before forgetting the base.
                if l != base
                    && let Some(previous) = self.base_bytes(p)?
                {
                    self.save_deleted_history(p, &previous, l.is_some())?;
                }
                if let Some((working, _)) = &local {
                    self.save_deleted_history(p, working, true)?;
                }
            }
            if l == r || (r.is_none() && (l != base || attached_log_delete)) {
                if let Some(b) = bytes {
                    self.preflight(p, &local, b)?;
                }
                self.commit_base(p, bytes)?;
                return Ok(());
            }
            let mut parked = None;
            let (result, kind) = match (&local, bytes) {
                (Some((local, l)), Some(remote)) if Some(*l) != base => {
                    let merged = merge3(p.kind(), self.base_bytes(p)?.as_deref(), local, remote);
                    let mut kind = ActionKind::Merged;
                    if !merged.conflicts.is_empty() {
                        kind = ActionKind::Parked;
                        parked = Some(Parked {
                            id: ItemId::generate().to_string(),
                            path: p.clone(),
                            at: jiff::Timestamp::now(),
                            base,
                            local: *l,
                            remote: Hash::of(remote),
                            conflicts: merged.conflicts,
                        });
                    }
                    (Some(merged.bytes), kind)
                }
                (_, Some(b)) => (Some(b.to_vec()), ActionKind::Pulled),
                (_, None) => (None, ActionKind::DeletedLocal),
            };
            if let Some(b) = &result {
                validate(p, b, self.state.store_id)?;
                self.preflight(p, &local, b)?;
            }
            // An item-only remote edit can restore a locally deleted item whose log
            // will never appear in this feed. Restore the log only after preflight.
            if p.kind() == DocKind::Item
                && l.is_none()
                && r.is_some()
                && !self.restore_deleted_history(p)?
            {
                continue;
            }
            if self.at_risk(p, r) && l != result.as_deref().map(Hash::of) {
                self.preserve(p, local.as_ref().map(|(b, _)| b.as_slice()))?;
            }
            if self.opts.dry_run {
                if result.is_none() {
                    self.report.recovery.insert(self.removal_directory(p));
                }
                self.projected.insert(
                    p.clone(),
                    result.map(|b| {
                        let h = Hash::of(&b);
                        (b, h)
                    }),
                );
                self.adopt(p, bytes)?;
            } else {
                let result_hash = result.as_deref().map(Hash::of);
                let step = Step::Install {
                    result: result_hash,
                    parked: parked.as_ref().map(|m| m.id.clone()),
                    removal: result_hash.is_none().then(|| checkpoint::Removal::new(l)),
                    expects_receipt: result_hash.is_some(),
                };
                // Initialize the rename slot before publishing the descriptor, including
                // after a crash that left an orphan from an earlier pull.
                state::optional(std::fs::remove_file(self.store.pull_receipt()))?;
                if let Some(data) = &result {
                    noted_core::store::fsio::write_atomic(&self.store.pull_stage(), data)?;
                } else {
                    state::optional(std::fs::remove_file(self.store.pull_stage()))?;
                }
                let mut cp = Checkpoint::prepare(self.store, self.state.store_id, p, bytes, step)?;
                if let (Some(meta), Some((local, _)), Some(remote)) = (&parked, &local, bytes) {
                    crate::conflicts::park(self.store, meta, local, remote)?;
                }
                checkpoint::check(checkpoint::Point::Park)?;
                let expect = l.map_or(Expect::Absent, Expect::Hash);
                let write = self
                    .store
                    .install_pull(p, result_hash, expect, &self.opts.actor);
                match write {
                    Ok(_) => (),
                    Err(StoreError::Stale { .. }) => {
                        cp.cancel(self.store)?;
                        continue;
                    }
                    Err(e @ (StoreError::NeedsSchema { .. } | StoreError::SchemaDown { .. })) => {
                        checkpoint::check(checkpoint::Point::Refused)?;
                        // The writer lock has been released. The published park may
                        // already be the only copy of the draft that lost this race.
                        Checkpoint::clear(self.store)?;
                        self.report.parked.extend(parked);
                        return Err(e.into());
                    }
                    Err(e) => return Err(doc_error(p, e)),
                }
                checkpoint::check(checkpoint::Point::Local)?;
                cp.confirm(self.store)?;
                self.retain_removal(&cp)?;
                self.adopt(p, bytes)?;
                Checkpoint::clear(self.store)?;
            }
            if let Some(meta) = parked {
                self.report.parked.push(meta);
            }
            self.record(p, kind);
            return Ok(());
        }
    }

    fn commit_base(&mut self, p: &DocPath, bytes: Option<&[u8]>) -> Result<(), SyncError> {
        if !self.opts.dry_run {
            Checkpoint::prepare(self.store, self.state.store_id, p, bytes, Step::Adopt)?;
        }
        self.adopt(p, bytes)?;
        if !self.opts.dry_run {
            Checkpoint::clear(self.store)?;
        }
        Ok(())
    }

    fn log_of_surviving_item(&self, p: &DocPath) -> Result<bool, SyncError> {
        let Some(id) = p.item_id().filter(|_| p.kind() == DocKind::Events) else {
            return Ok(false);
        };
        let item = DocPath::item(&id);
        // A v1 log DELETE may have been sent before another client restored the item.
        // Even an agreed, unchanged item can therefore be the survivor of a deletion.
        Ok(self.local(&item)?.is_some())
    }

    fn deleted_history_dir(&self, log: &DocPath) -> PathBuf {
        Path::new(config::STATE_DIR)
            .join("conflicts/deleted-events")
            .join(self.state.store_id.to_string())
            .join(log.as_str())
    }

    // A v1 log DELETE checks only that log. Save exact preimages before sending a
    // deletion or adopting an ambiguous tombstone, including across a lost reply.
    fn save_deleted_history(
        &mut self,
        log: &DocPath,
        bytes: &[u8],
        revive: bool,
    ) -> Result<(), SyncError> {
        let hash = Hash::of(bytes);
        let directory = self.deleted_history_dir(log);
        let copy = directory.join(hash.to_string());
        if !self.opts.dry_run {
            noted_core::store::fsio::write_atomic(&self.store.dir().join(&copy), bytes)?;
            let marker = self.store.dir().join(directory).join("latest.json");
            if revive {
                state::write_json(&marker, &hash)?;
            } else {
                state::optional(std::fs::remove_file(marker))?;
            }
        }
        self.report.recovery.insert(copy);
        Ok(())
    }

    fn deleted_history(&mut self, log: &DocPath) -> Result<Option<Vec<u8>>, SyncError> {
        let directory = self.deleted_history_dir(log);
        let marker = self.store.dir().join(&directory).join("latest.json");
        let Some(hash): Option<Hash> = state::read_json(&marker)? else {
            return Ok(None);
        };
        let copy = directory.join(hash.to_string());
        let file = self.store.dir().join(&copy);
        let bytes = state::bounded(std::fs::File::open(&file)?, &file)?;
        if Hash::of(&bytes) != hash {
            return Err(invalid(&file, "incorrect deleted activity copy"));
        }
        self.report.recovery.insert(copy);
        Ok(Some(bytes))
    }

    // Prefer the confirmed ancestor, or the saved deletion candidate after its base was
    // retired. Newer log revisions still follow the normal feed rules.
    // Do this before installing the item, so a retry cannot lose
    // the fact that the missing log belonged to a local item deletion.
    fn restore_deleted_history(&mut self, item: &DocPath) -> Result<bool, SyncError> {
        let Some(id) = item.item_id() else {
            return Ok(true);
        };
        let log = DocPath::events(&id);
        if self.local(&log)?.is_some() {
            return Ok(true);
        }
        let history = match self.base_bytes(&log)? {
            Some(base) => Some(base),
            None => self.deleted_history(&log)?,
        };
        if let Some(bytes) = history {
            if self.opts.dry_run {
                let h = Hash::of(&bytes);
                self.projected.insert(log.clone(), Some((bytes, h)));
            } else {
                use noted_core::store::{BatchAction, BatchDoc};
                let docs = [
                    BatchDoc {
                        path: item.clone(),
                        expected: None,
                        action: BatchAction::Check,
                    },
                    BatchDoc {
                        path: log.clone(),
                        expected: None,
                        action: BatchAction::Write(bytes),
                    },
                ];
                match self.store.apply_batch(None, &docs, &self.opts.actor) {
                    Ok(_) => (),
                    Err(StoreError::Stale { .. }) => return Ok(false),
                    Err(e) => return Err(doc_error(&log, e)),
                }
            }
            self.record(&log, ActionKind::Pulled);
        }
        Ok(true)
    }

    fn local_hashes(&self) -> Result<BTreeMap<DocPath, Hash>, SyncError> {
        let mut local: BTreeMap<_, _> = if let Some(snapshot) = &self.snapshot {
            snapshot.docs.clone()
        } else {
            self.store.list()?.into_iter().collect()
        };
        for (p, v) in &self.projected {
            if let Some(h) = hash(v) {
                local.insert(p.clone(), h);
            } else {
                local.remove(p);
            }
        }
        Ok(local)
    }

    fn check_push_schema(&self, marker: &[u8], max_schema: u32) -> Result<u32, SyncError> {
        let schema = marker_schema(marker)?;
        check_capacity(schema, max_schema)?;
        if schema < config::SCHEMA {
            self.check_working_consistency()?;
        }
        Ok(schema)
    }

    // Full admission at push entry and after the marker's own acknowledgement.
    fn checked_push_marker(
        &self,
        expected: Option<Hash>,
        max_schema: u32,
    ) -> Result<Doc, SyncError> {
        let marker = DocPath::config();
        let Some((bytes, observed)) = self.local(&marker)? else {
            return if expected.is_some() {
                Ok(None)
            } else {
                Err(doc_error(&marker, "cannot delete store marker"))
            };
        };
        let schema = self.check_push_schema(&bytes, max_schema)?;
        if schema < config::SCHEMA {
            // The scan can take time; make sure its marker still agrees with the plan.
            if hash(&self.local(&marker)?) != expected {
                return Ok(None);
            }
        }
        Ok((Some(observed) == expected).then_some((bytes, observed)))
    }

    // Once admitted, the marker's base is the exact version that allows
    // dependent requests. Check its live hash between calls; a new working
    // version needs its own admission and push before any further transfer.
    fn marker_still_agrees(&self, max_schema: u32) -> Result<bool, SyncError> {
        let path = DocPath::config();
        let Some((bytes, observed)) = self.local(&path)? else {
            return Ok(false);
        };
        if Some(observed) == self.base_hash(&path) {
            return Ok(true);
        }
        self.check_push_schema(&bytes, max_schema)?;
        Ok(false)
    }

    fn push(
        &mut self,
        local: &BTreeMap<DocPath, Hash>,
        max_schema: u32,
    ) -> Result<bool, SyncError> {
        let marker = DocPath::config();
        let planned = local.get(&marker).copied();
        let Some(working) = self.checked_push_marker(planned, max_schema)? else {
            return Ok(false);
        };
        let mut pending = differences(local, Some(&self.state));
        if pending.remove(&marker) {
            if !self.push_path(&marker, Some(working))? {
                return Ok(false);
            }
            if self.checked_push_marker(planned, max_schema)?.is_none() {
                return Ok(false);
            }
        }
        let mut pending: Vec<_> = pending.into_iter().collect();
        pending.sort_by_key(|p| match p.kind() {
            DocKind::Config => 0,
            DocKind::BlobMeta => 1,
            DocKind::Workflow => 2,
            DocKind::Item => 3,
            DocKind::Events => 4,
        });
        let mut blobs = BTreeMap::new();
        for p in &pending {
            let Some(expected) = local.get(p) else {
                continue;
            };
            if let Some(h) = p.blob_hash() {
                blobs.insert(h, p);
            } else if p.kind() == DocKind::Item
                && let Some((bytes, h)) = self.local(p)?
                && h == *expected
            {
                let needs = required_schema(p, &bytes);
                if needs > config::MIN_SCHEMA && needs > self.local_schema()? {
                    return Err(SyncError::Inconsistent {
                        path: p.clone(),
                        needs,
                        server: false,
                    });
                }
                for resource in Item::parse(&bytes).map_err(|e| doc_error(p, e))?.resources {
                    for blob in [resource.archive, resource.file].into_iter().flatten() {
                        blobs.insert(blob, p);
                    }
                }
            }
        }
        for (h, p) in blobs {
            if !self.upload_blob(p, h, max_schema)? {
                return Ok(false);
            }
        }
        for p in pending {
            // A conditional item DELETE may have met an unseen edit (412). The log
            // DELETE would still match its own base; wait for the item decision first.
            if p.kind() == DocKind::Events
                && !local.contains_key(&p)
                && let Some(item) = p.item_id().map(|id| DocPath::item(&id))
                && !local.contains_key(&item)
                && self.base_hash(&item).is_some()
            {
                continue;
            }
            let working = self.local(&p)?;
            // A later edit may reference a blob or description outside this round's upload plan.
            if hash(&working) == local.get(&p).copied() {
                if !self.marker_still_agrees(max_schema)? {
                    return Ok(false);
                }
                self.push_path(&p, working)?;
            }
        }
        self.marker_still_agrees(max_schema)
    }

    fn upload_blob(&self, p: &DocPath, h: Hash, max_schema: u32) -> Result<bool, SyncError> {
        if !self.marker_still_agrees(max_schema)? {
            return Ok(false);
        }
        if !self.remote.has_blob(&h)? {
            let mut file = self
                .store
                .open_blob(&h)?
                .ok_or_else(|| doc_error(p, "blob bytes are missing"))?;
            let size = file.metadata()?.len();
            if size > limits::MAX_BLOB_BYTES {
                return Err(doc_error(p, "blob exceeds size limit"));
            }
            if !self.marker_still_agrees(max_schema)? {
                return Ok(false);
            }
            if !self.opts.dry_run {
                self.remote.put_blob(&h, &mut file, size)?;
            }
        }
        Ok(true)
    }

    fn push_path(&mut self, p: &DocPath, local: Doc) -> Result<bool, SyncError> {
        let planned = hash(&local);
        let b = self.base_hash(p);
        let bytes = local.as_ref().map(|(b, _)| b.as_slice());
        if let Some(bytes) = bytes {
            validate(p, bytes, self.state.store_id)?;
            self.preflight(p, &local, bytes).map_err(|err| match err {
                SyncError::Store(StoreError::NeedsSchema { path, needs, .. }) => {
                    SyncError::Inconsistent {
                        path,
                        needs,
                        server: false,
                    }
                }
                other => other,
            })?;
        } else if p.kind() == DocKind::Config {
            return Err(doc_error(p, "cannot delete store marker"));
        }
        if bytes.is_none()
            && p.kind() == DocKind::Events
            && let Some(previous) = self.base_bytes(p)?
        {
            self.save_deleted_history(p, &previous, !self.log_of_surviving_item(p)?)?;
        }
        if !self.opts.dry_run {
            let step = Step::PushSince {
                remote: self.state.remote.clone(),
                seq: self.state.last_seq,
            };
            let mut cp = Checkpoint::prepare(self.store, self.state.store_id, p, bytes, step)?;
            let expect = b.map_or(Expect::Absent, Expect::Hash);
            let sent = match bytes {
                Some(b) => self.remote.put_doc(p, b, expect),
                None => self.remote.delete_doc(p, expect),
            };
            match sent {
                Ok(w) if w.hash == hash(&local) => (),
                Ok(_) => return Err(protocol(format!("{p}: wrong hash in write response")).into()),
                Err(RemoteError::Stale { .. }) => {
                    Checkpoint::clear(self.store)?;
                    self.report.pending.push(p.clone());
                    return Ok(false);
                }
                Err(e) => {
                    // V1 rejects these requests before mutating the doc. Only the current
                    // checkpoint is discharged; an earlier unanswered request can still arrive.
                    if matches!(
                        e,
                        RemoteError::Unauthorized
                            | RemoteError::Rejected {
                                status: 400 | 401 | 403 | 404 | 412 | 413 | 422 | 428,
                                ..
                            }
                    ) && let Err(cleanup) = Checkpoint::clear(self.store)
                    {
                        tracing::warn!(path = %p, error = %cleanup, "could not remove refused write checkpoint");
                    }
                    return Err(transfer_error(p, e));
                }
            }
            if self.at_risk(p, planned) {
                self.preserve_match(p, bytes)?;
            }
            cp.confirm(self.store)?;
            self.adopt(p, bytes)?;
            Checkpoint::clear(self.store)?;
        } else {
            self.set_base_hash(p, planned);
            self.settled(p, planned)?;
        }
        self.record(
            p,
            if bytes.is_some() {
                ActionKind::Pushed
            } else {
                ActionKind::DeletedRemote
            },
        );
        Ok(true)
    }

    fn fetch_blobs(&self, max_schema: u32) -> Result<(), SyncError> {
        for (p, _) in self.store.list()? {
            if let Some(h) = p.blob_hash()
                && !self.store.has_blob(&h)
            {
                if !self.marker_still_agrees(max_schema)? {
                    break;
                }
                if !crate::remote::fetch_missing_blob(self.store, self.remote, &h)? {
                    return Err(doc_error(&p, "blob is missing on the server"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_replaced_since_the_push_plan_stops_before_any_remote_call() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "original").unwrap();
        let marker = DocPath::config();
        let (mut config, base) = noted_core::ops::load_config(&store).unwrap();
        let remote = crate::HttpRemote::new("http://127.0.0.1:0", None).unwrap();
        let mut run = Run {
            store: &store,
            remote: &remote,
            snapshot: None,
            opts: &SyncOptions {
                actor: "test".into(),
                blobs: BlobPolicy::Eager,
                dry_run: false,
            },
            state: SyncState {
                schema: 1,
                remote: remote.url().into(),
                store_id: config.id,
                last_seq: 0,
                last_sync: None,
                docs: BTreeMap::from([(marker.clone(), DocState { hash: base })]),
            },
            waiting: Default::default(),
            projected: Default::default(),
            bases: Default::default(),
            report: Default::default(),
        };
        config.name = "planned".into();
        store
            .write(&marker, &config.to_bytes(), Expect::Hash(base), "test")
            .unwrap();
        // A blob in the plan would ordinarily need at least a HEAD request.
        let blob = BlobMeta {
            schema: 1,
            sha256: store.put_blob(b"blob").unwrap(),
            size: 4,
            media_type: "application/octet-stream".into(),
            file_name: None,
        };
        store
            .write(
                &DocPath::blob_meta(&blob.sha256),
                &blob.to_bytes(),
                Expect::Absent,
                "test",
            )
            .unwrap();
        let planned = run.local_hashes().unwrap();
        config.name = "later".into();
        store
            .write(
                &marker,
                &config.to_bytes(),
                Expect::Hash(planned[&marker]),
                "test",
            )
            .unwrap();
        assert!(!run.push(&planned, config::SCHEMA).unwrap());
        assert!(run.report.actions.is_empty() && run.report.pending.is_empty());
        assert_eq!(run.base_hash(&marker), Some(base));
        assert!(!store.state_dir().join("sync/inflight.json").exists());
    }

    #[test]
    fn info_accepts_only_supported_actual_store_schemas() {
        let mut info = proto::Info {
            protocol: proto::PROTOCOL,
            store_id: ItemId::from_parts(1, 1),
            name: "test".into(),
            schema: 1,
            max_schema: config::SCHEMA,
            seq: 0,
            version: "test".into(),
        };
        for schema in [1, 2, 3] {
            info.schema = schema;
            assert!(check_info(&info, Some((info.store_id, schema))).is_ok());
        }
        for schema in [0, 4] {
            info.schema = schema;
            assert!(
                matches!(check_info(&info, None), Err(SyncError::Unsupported {what:"schema",found,supported:3}) if found == schema)
            );
        }
    }
}
