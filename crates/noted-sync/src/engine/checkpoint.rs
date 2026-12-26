//! One in-flight path, protected by the device-state lock. The payload is always the exact
//! remote base to adopt, never the proposed local merge. Publish it before the descriptor;
//! retire the descriptor first so an orphaned payload is harmless.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use noted_core::config::MIN_SCHEMA;
use noted_core::store::fsio::write_atomic;
use noted_core::store::required_schema;
use noted_core::{DocKind, DocPath, Hash, ItemId, Store, StoreError};
use serde::{Deserialize, Serialize};

use super::{ActionKind, Run, SyncError, hash};
use crate::conflicts::ParkedContent;
use crate::state::{self, invalid, optional};

const INTENT: &str = "sync/inflight.json";
const PAYLOAD: &str = "sync/inflight.bytes";

// Obsolete private files, including oversized ones, are not checkpoint evidence.
fn candidate_bytes(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, SyncError> {
    let Some(file) = optional(File::open(path))? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Removal {
    id: ItemId,
    before: Option<Hash>,
}

impl Removal {
    pub(super) fn new(before: Option<Hash>) -> Self {
        Self {
            id: ItemId::generate(),
            before,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) enum Step {
    // Legacy pull: neither a plan nor an observed hash proves installation.
    Pull {
        result: Option<Hash>,
        since: u64,
        parked: Option<String>,
    },
    // Write: the staged result disappears in the installing rename. Delete: the live
    // document appears in the previously empty slot in the deleting rename.
    Install {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        result: Option<Hash>,
        parked: Option<String>,
        #[serde(default)]
        removal: Option<Removal>,
        #[serde(default)]
        expects_receipt: bool,
    },
    // Legacy descriptor without a feed position. Re-plan from the last confirmed base.
    Push,
    // The request may have committed after this completed pull, even without a reply.
    PushSince {
        remote: String,
        seq: u64,
    },
    // Only the base and state remain. Never replay the local or HTTP write.
    Adopt,
    // The delete committed; move its inode to the recovery name before freeing the slot.
    AdoptRemoval(Removal),
}

#[derive(Serialize, Deserialize)]
pub(super) struct Checkpoint {
    store_id: ItemId,
    path: DocPath,
    target: Option<Hash>,
    step: Step,
}

impl Checkpoint {
    fn published_park(&self, store: &Store) -> Result<Option<ParkedContent>, SyncError> {
        let (Step::Install {
            parked: Some(id), ..
        }
        | Step::Pull {
            parked: Some(id), ..
        }) = &self.step
        else {
            return Ok(None);
        };
        match crate::conflicts::content(store, id) {
            Ok(record)
                if self.path == record.meta.path && self.target == Some(record.meta.remote) =>
            {
                Ok(Some(record))
            }
            Ok(_) => Err(invalid(
                &store.state_dir().join(INTENT),
                "parked merge does not match checkpoint",
            )),
            Err(SyncError::NoSuchConflict(_)) => Ok(None), // interrupted before publication
            Err(e) => Err(e),
        }
    }

    fn payload(&self, store: &Store) -> Result<Option<Vec<u8>>, SyncError> {
        self.target
            .map(|h| {
                let path = store.state_dir().join(PAYLOAD);
                let bytes = state::bounded(File::open(&path)?, &path)?;
                if Hash::of(&bytes) != h {
                    return Err(invalid(&path, "checkpoint payload hash mismatch"));
                }
                Ok(bytes)
            })
            .transpose()
    }

    pub(super) fn prepare(
        store: &Store,
        store_id: ItemId,
        path: &DocPath,
        bytes: Option<&[u8]>,
        step: Step,
    ) -> Result<Self, SyncError> {
        if let Some(bytes) = bytes {
            write_atomic(&store.state_dir().join(PAYLOAD), bytes)?;
        }
        let cp = Self {
            store_id,
            path: path.clone(),
            target: bytes.map(Hash::of),
            step,
        };
        state::write_json(&store.state_dir().join(INTENT), &cp)?;
        Ok(cp)
    }

    pub(super) fn confirm(&mut self, store: &Store) -> Result<(), SyncError> {
        #[cfg(test)]
        if matches!(self.step, Step::PushSince { .. }) {
            check(Point::Sent)?;
        }
        self.confirm_step();
        state::write_json(&store.state_dir().join(INTENT), self)
    }

    fn confirm_step(&mut self) {
        match &self.step {
            Step::AdoptRemoval(_) => (),
            Step::Install {
                result: None,
                removal,
                ..
            } => {
                self.step =
                    Step::AdoptRemoval(removal.clone().unwrap_or_else(|| Removal::new(None)));
            }
            _ => self.step = Step::Adopt,
        }
    }

    pub(super) fn clear(store: &Store) -> Result<(), SyncError> {
        optional(fs::remove_file(store.state_dir().join(INTENT)))?;
        check(Point::Unlinked)?;
        Self::clear_slots(store)
    }

    pub(super) fn finish_clear(store: &Store) -> Result<(), SyncError> {
        if !store.state_dir().join(INTENT).try_exists()? {
            Self::clear_slots(store)?;
        }
        Ok(())
    }

    fn clear_slots(store: &Store) -> Result<(), SyncError> {
        optional(fs::remove_file(store.state_dir().join(PAYLOAD)))?;
        optional(fs::remove_file(store.pull_stage()))?;
        optional(fs::remove_file(store.pull_receipt()))?;
        Ok(())
    }

    pub(super) fn cancel(&self, store: &Store) -> Result<(), SyncError> {
        if let Step::Install {
            parked: Some(id), ..
        } = &self.step
        {
            match crate::conflicts::remove(store, id) {
                Ok(()) | Err(SyncError::NoSuchConflict(_)) => (),
                Err(e) => return Err(e),
            }
        }
        Self::clear(store)
    }
}

impl Run<'_> {
    fn preserve_uncertain_pull(&mut self, cp: &Checkpoint) -> Result<(), SyncError> {
        self.preserve(&cp.path, self.base_bytes(&cp.path)?.as_deref())?;
        self.preserve_match(&cp.path, cp.payload(self.store)?.as_deref())?;
        self.report.recovery.insert(
            std::path::Path::new(noted_core::config::STATE_DIR)
                .join("conflicts/unacknowledged")
                .join(cp.path.as_str()),
        );
        Ok(())
    }

    pub(super) fn removal_directory(&self, path: &DocPath) -> std::path::PathBuf {
        std::path::Path::new(noted_core::config::STATE_DIR)
            .join("conflicts/deleted-files")
            .join(self.state.store_id.to_string())
            .join(path.as_str())
    }

    pub(super) fn retain_removal(&mut self, cp: &Checkpoint) -> Result<(), SyncError> {
        let Step::AdoptRemoval(removal) = &cp.step else {
            return Ok(());
        };
        let directory = self.removal_directory(&cp.path);
        let copy = directory.join(removal.id.to_string());
        let kept = self.store.dir().join(&copy);
        let slot = self.store.pull_stage();
        let file = if slot.try_exists()? {
            let file = File::open(&slot)?;
            if !self.opts.dry_run {
                fs::create_dir_all(self.store.dir().join(&directory))?;
                fs::rename(&slot, &kept)?;
            }
            file
        } else {
            File::open(&kept)? // retry after the rename but before adopting the tombstone
        };
        // An editor can still be holding the deleted inode. Even if the comparison
        // matches today, keep the inode itself: a later descriptor save follows it.
        let changed = file.metadata()?.len() > noted_core::limits::MAX_DOC_BYTES
            || Some(Hash::of(&state::bounded(file, &kept)?)) != removal.before;
        self.report
            .recovery
            .insert(if changed && removal.before.is_some() {
                copy
            } else {
                directory
            });
        Ok(())
    }

    pub(super) fn recover(&mut self, same_timeline_head: Option<u64>) -> Result<(), SyncError> {
        let dir = self.store.state_dir();
        let Some(mut cp): Option<Checkpoint> = state::read_json(&dir.join(INTENT))? else {
            return Ok(());
        };
        if cp.store_id != self.state.store_id {
            return Err(invalid(
                &dir.join(INTENT),
                "checkpoint belongs to a different store",
            ));
        }
        let park = cp.published_park(self.store)?;
        if let Some(record) = &park {
            self.report.recovery.insert(
                Path::new(noted_core::config::STATE_DIR)
                    .join("conflicts")
                    .join(&record.meta.id),
            );
        }
        let applied = match &cp.step {
            Step::Adopt | Step::AdoptRemoval(_) => true,
            Step::Push | Step::PushSince { .. } => self.recover_push(&cp, same_timeline_head)?,
            Step::Install { result: None, .. } => self.store.pull_stage().try_exists()?,
            Step::Install {
                result: Some(result),
                expects_receipt,
                ..
            } => self.recover_write(&cp, *result, *expects_receipt, park)?,
            Step::Pull { result, since, .. } => {
                // A later edit may have replaced the result (even with the original bytes).
                // The coalesced change feed would hide our intermediate write in that case.
                self.preserve_uncertain_pull(&cp)?;
                let live = hash(&self.local(&cp.path)?);
                if live == *result
                    || state::observed(self.store, &cp.path, *since, *result)?.is_some_and(
                        |change| self.snapshot.as_ref().is_none_or(|s| change.seq <= s.head),
                    )
                {
                    true
                } else if let (Some(record), Some(result)) = (park, result) {
                    self.resume_park(record, &cp, *result, None)?
                } else {
                    false
                }
            }
        };
        if applied {
            let bytes = cp.payload(self.store)?;
            // A recovered Adopt may already have been confirmed by an older client, which
            // did not record whether it inferred that confirmation from matching hashes.
            if !matches!(cp.step, Step::Pull { .. } | Step::Install { .. }) {
                self.preserve_match(&cp.path, bytes.as_deref())?;
            }
            if matches!(cp.step, Step::Adopt)
                && cp.target.is_none()
                && self.store.pull_stage().try_exists()?
            {
                // A previous binary could confirm the deletion without retiring its slot.
                cp.step = Step::AdoptRemoval(Removal::new(None));
            }
            if self.opts.dry_run {
                cp.confirm_step();
            } else {
                cp.confirm(self.store)?;
            }
            self.retain_removal(&cp)?;
            self.adopt(&cp.path, bytes.as_deref())?;
            if !self.opts.dry_run {
                Checkpoint::clear(self.store)?;
            }
        } else if !self.opts.dry_run {
            // If someone replaced the draft after it was parked, the record can be its only
            // remaining copy. Leave it intact and plan the new draft against the old base.
            Checkpoint::clear(self.store)?;
        }
        Ok(())
    }

    fn recover_write(
        &mut self,
        cp: &Checkpoint,
        result: Hash,
        expects_receipt: bool,
        park: Option<ParkedContent>,
    ) -> Result<bool, SyncError> {
        #[cfg(test)]
        check(Point::RecoverWrite)?;
        let confirmed = expects_receipt
            && candidate_bytes(&self.store.pull_receipt(), result.as_bytes().len() as u64)?
                .as_deref()
                == Some(result.as_bytes());
        let slot = self.store.pull_stage();
        if confirmed && !slot.try_exists()? {
            return Ok(true);
        }

        self.preserve_uncertain_pull(cp)?;
        let staged = candidate_bytes(&slot, noted_core::limits::MAX_DOC_BYTES)?
            .filter(|b| Hash::of(b) == result);
        if let Some(bytes) = &staged {
            // May be the only remaining copy of a compatible merge or checked no-op.
            self.preserve(&cp.path, Some(bytes))?;
        }
        // A receipt certifies the write irrespective of what's now in the slot.
        if confirmed {
            return Ok(true);
        }
        let live = self.local(&cp.path)?;
        if let Some((bytes, h)) = &live
            && *h == result
        {
            return self.can_resume_without_receipt(&cp.path, &live, bytes);
        }
        if let Some(record) = park {
            self.resume_park(record, cp, result, staged)
        } else {
            Ok(false)
        }
    }

    fn can_resume_without_receipt(
        &self,
        path: &DocPath,
        live: &super::Doc,
        bytes: &[u8],
    ) -> Result<bool, SyncError> {
        if path.kind() != DocKind::Config {
            // A crash at a refusal leaves exactly the same plan as a crash before
            // install. Today's marker, even if repaired, cannot prove admission
            // then. Replan from the feed if a separate marker could have refused it.
            return Ok(required_schema(path, bytes) <= MIN_SCHEMA);
        }
        // For the marker itself the checked working version is the precondition.
        match self.preflight(path, live, bytes) {
            Ok(()) => Ok(true),
            Err(SyncError::Store(
                StoreError::NeedsSchema { .. } | StoreError::SchemaDown { .. },
            )) => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn recover_push(&mut self, cp: &Checkpoint, head: Option<u64>) -> Result<bool, SyncError> {
        let (position, observed) = match (&cp.step, head) {
            (Step::PushSince { remote, seq }, Some(head))
                if remote == &self.state.remote && *seq == self.state.last_seq =>
            {
                (
                    Some((remote.clone(), *seq)),
                    self.observed_push(cp, *seq, head)?,
                )
            }
            _ => (None, false),
        };
        // A future return to the original precondition can let a delayed request succeed
        // even after a retry was acknowledged. Retain exact bytes, including recreations.
        self.preserve(&cp.path, self.base_bytes(&cp.path)?.as_deref())?;
        if !observed {
            // Publish before freeing the shared slot. An empty feed only says "not yet".
            self.remember(&cp.path, position, cp.target)?;
        }
        Ok(observed)
    }

    // Only a journaled version (including a tombstone) establishes a common base. A GET can
    // observe a file replacement before the server commits or rolls it back. Do not consume
    // the pull cursor here: other paths on these pages still have to be applied normally.
    fn observed_push(&self, cp: &Checkpoint, mut since: u64, head: u64) -> Result<bool, SyncError> {
        while since < head {
            let page = self.changes_after(since)?;
            for change in &page.changes {
                if change.seq > head {
                    return Ok(false);
                }
                if change.path == cp.path {
                    return Ok(change.hash == cp.target);
                }
            }
            if !page.more {
                break;
            }
            since = page.seq;
        }
        Ok(false)
    }

    fn resume_park(
        &mut self,
        record: ParkedContent,
        cp: &Checkpoint,
        result: Hash,
        saved: Option<Vec<u8>>,
    ) -> Result<bool, SyncError> {
        let live = self.local(&cp.path)?;
        if hash(&live) != Some(record.meta.local) {
            return Ok(false);
        }
        let path = &cp.path;
        let staged = matches!(cp.step, Step::Install { .. });
        let restage = staged && saved.is_none();
        let bytes = if let Some(bytes) = saved {
            bytes
        } else {
            let merged = noted_core::merge3(
                path.kind(),
                self.base_bytes(path)?.as_deref(),
                &record.local,
                &record.remote,
            )
            .bytes;
            // A newer merge implementation need not reproduce a legacy plan.
            if Hash::of(&merged) != result {
                return Ok(false);
            }
            merged
        };
        if !self.can_resume_without_receipt(path, &live, &bytes)? {
            // Recovery already lists the original park. This run has not merged yet.
            return Ok(false);
        }
        if self.opts.dry_run {
            self.projected.insert(path.clone(), Some((bytes, result)));
        } else {
            let expect = noted_core::Expect::Hash(record.meta.local);
            let write = if staged {
                if restage {
                    write_atomic(&self.store.pull_stage(), &bytes)?;
                }
                self.store
                    .install_pull(path, Some(result), expect, &self.opts.actor)
            } else {
                self.store.write(path, &bytes, expect, &self.opts.actor)
            };
            match write {
                Ok(_) => (),
                Err(StoreError::Stale { .. }) => return Ok(false),
                Err(StoreError::NeedsSchema { .. } | StoreError::SchemaDown { .. }) => {
                    self.report.parked.push(record.meta);
                    return Ok(false);
                }
                Err(e) => return Err(e.into()),
            }
        }
        self.report.parked.push(record.meta);
        self.record(path, ActionKind::Parked);
        Ok(true)
    }
}

pub(super) fn unacknowledged_path(store: &Store) -> Result<Option<DocPath>, SyncError> {
    let cp: Option<Checkpoint> = state::read_json(&store.state_dir().join(INTENT))?;
    Ok(cp
        .filter(|c| matches!(c.step, Step::Push | Step::PushSince { .. }))
        .map(|c| c.path))
}

pub(crate) fn ensure_park_complete(store: &Store, id: &str) -> Result<(), SyncError> {
    let path = store.state_dir().join(INTENT);
    if let Some(Checkpoint {
        step:
            Step::Pull {
                parked: Some(inflight),
                ..
            }
            | Step::Install {
                parked: Some(inflight),
                ..
            },
        ..
    }) = state::read_json(&path)?
        && inflight == id
    {
        return Err(invalid(
            &path,
            "sync was interrupted while parking this version; sync again to finish",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Point {
    Park,
    Refused,
    Unlinked,
    #[cfg(test)]
    Sent,
    #[cfg(test)]
    MarkerGet,
    #[cfg(test)]
    ItemGet,
    #[cfg(test)]
    RecoverWrite,
    Local,
    Base,
    State,
}

#[cfg(test)]
thread_local! { pub(super) static INTERRUPT: std::cell::Cell<Option<Point>> = const { std::cell::Cell::new(None) }; }

#[cfg(test)]
type Hook = (Point, Box<dyn FnOnce()>);
#[cfg(test)]
thread_local! { static HOOK: std::cell::Cell<Option<Hook>> = const { std::cell::Cell::new(None) }; }

#[inline]
pub(super) fn check(_point: Point) -> Result<(), SyncError> {
    #[cfg(test)]
    if let Some((point, action)) = HOOK.take() {
        if point == _point {
            action();
        } else {
            HOOK.set(Some((point, action)));
        }
    }
    #[cfg(test)]
    if INTERRUPT.get() == Some(_point) {
        INTERRUPT.set(None);
        return Err(std::io::Error::other("injected checkpoint interruption").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::io::{Read, Write};

    use super::*;
    use crate::{
        BlobPolicy, Remote, RemoteError, SyncOptions, clone_store, conflicts, read_conflict, sync,
    };
    use noted_core::{Expect, Item, proto};

    struct Peer(Store);
    impl Remote for Peer {
        fn url(&self) -> &str {
            "http://127.0.0.1"
        }
        fn info(&self) -> Result<proto::Info, RemoteError> {
            let config = self.0.config().unwrap();
            Ok(proto::Info {
                // v1.1 adapter: WP-106b replaces this body.
                max_schema: noted_core::config::SCHEMA,
                protocol: proto::PROTOCOL,
                schema: config.schema,
                name: config.name,
                store_id: config.id,
                seq: self.0.head_seq(),
                version: "test".into(),
            })
        }
        fn changes(&self, s: u64, l: usize) -> Result<proto::ChangePage, RemoteError> {
            Ok(self.0.changes_since(s, l).unwrap())
        }
        fn get_doc(&self, p: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, RemoteError> {
            if *p == DocPath::config() {
                check(Point::MarkerGet).map_err(|e| RemoteError::Transport(e.to_string()))?;
            } else if p.item_id().is_some() {
                check(Point::ItemGet).map_err(|e| RemoteError::Transport(e.to_string()))?;
            }
            Ok(self.0.read(p).unwrap())
        }
        fn put_doc(&self, p: &DocPath, b: &[u8], e: Expect) -> Result<proto::Written, RemoteError> {
            let c = self.0.write(p, b, e, "laptop").unwrap();
            Ok(proto::Written {
                seq: c.seq,
                hash: c.hash,
            })
        }
        fn delete_doc(
            &self,
            path: &DocPath,
            expect: Expect,
        ) -> Result<proto::Written, RemoteError> {
            let change = self.0.delete(path, expect, "laptop").unwrap();
            Ok(proto::Written {
                seq: change.seq,
                hash: None,
            })
        }
        fn has_blob(&self, _: &Hash) -> Result<bool, RemoteError> {
            unreachable!("scenario has no blobs")
        }
        fn get_blob(&self, _: &Hash, _: &mut dyn Write) -> Result<bool, RemoteError> {
            unreachable!("scenario has no blobs")
        }
        fn put_blob(&self, _: &Hash, _: &mut dyn Read, _: u64) -> Result<(), RemoteError> {
            unreachable!("scenario has no blobs")
        }
    }

    #[derive(Debug, PartialEq)]
    struct Outcome {
        docs: BTreeMap<DocPath, Vec<u8>>,
        parked: Vec<(Vec<u8>, Vec<u8>)>,
    }

    fn options() -> SyncOptions {
        SyncOptions {
            actor: "test".into(),
            dry_run: false,
            blobs: BlobPolicy::Lazy,
        }
    }

    fn on(point: Point, action: impl FnOnce() + 'static) {
        HOOK.set(Some((point, Box::new(action))));
    }

    fn sample_todo() -> Item {
        Item::parse(include_bytes!(
            "../../../../tests/fixtures/store-v12/items/01M8RQKXBG0000000000000006.md"
        ))
        .unwrap()
    }

    fn multiline(item: &mut Item) {
        item.todo.as_mut().unwrap().stages[0].note = Some("first line\nsecond line".into());
    }

    fn no_transients(s: &Store) {
        for path in [
            s.pull_receipt(),
            s.pull_stage(),
            s.state_dir().join(INTENT),
            s.state_dir().join(PAYLOAD),
        ] {
            assert!(
                !path.try_exists().unwrap(),
                "{} remains",
                path.file_name().unwrap().to_string_lossy()
            );
        }
    }

    type Documents = BTreeMap<DocPath, Vec<u8>>;

    fn agreed_and_working(s: &Store) -> (state::SyncState, Documents, Documents) {
        let state = state::SyncState::load(s).unwrap().unwrap();
        let bases = state
            .docs
            .keys()
            .map(|p| (p.clone(), state::read_base(s, p).unwrap().unwrap()))
            .collect();
        let working = s
            .list()
            .unwrap()
            .into_iter()
            .map(|(p, _)| {
                let (b, _) = s.read(&p).unwrap().unwrap();
                (p, b)
            })
            .collect();
        (state, bases, working)
    }

    // A confirmed schema-2 marker, a conflict between two titles, and a multiline
    // note from the server. Only the *merged* draft needs the raised marker locally.
    struct Race {
        _dir: tempfile::TempDir,
        peer: Peer,
        client: Store,
        path: DocPath,
        lower: Vec<u8>,
        draft: Vec<u8>,
        elsewhere: Option<DocPath>,
    }

    impl Race {
        fn new(elsewhere: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let peer = Peer(Store::init(&dir.path().join("server"), "test").unwrap());
            let (lower, seen) = peer.0.read(&DocPath::config()).unwrap().unwrap();
            noted_core::ops::set_columns(&peer.0, &["work".into()], Expect::Hash(seen), "test")
                .unwrap();
            let mut item = sample_todo();
            let path = DocPath::item(&item.id);
            peer.0
                .write(&path, &item.to_bytes(), Expect::Absent, "test")
                .unwrap();
            let elsewhere = elsewhere.then(|| {
                let mut other = item.clone();
                other.id = ItemId::generate();
                multiline(&mut other);
                let p = DocPath::item(&other.id);
                peer.0
                    .write(&p, &other.to_bytes(), Expect::Absent, "test")
                    .unwrap();
                p
            });
            let client = clone_store(&peer, &dir.path().join("client"), "test").unwrap();
            item.title = "local title".into();
            let draft = item.to_bytes();
            client.write(&path, &draft, Expect::Any, "test").unwrap();
            item.title = "remote title".into();
            multiline(&mut item);
            peer.0
                .write(&path, &item.to_bytes(), Expect::Any, "test")
                .unwrap();
            Self {
                _dir: dir,
                peer,
                client,
                path,
                lower,
                draft,
                elsewhere,
            }
        }

        // Capture the id at publication, not by selecting a park after recovery.
        fn lower_at_park(
            &self,
            after: impl FnOnce() + 'static,
        ) -> std::rc::Rc<std::cell::OnceCell<String>> {
            let original = std::rc::Rc::new(std::cell::OnceCell::new());
            let id = original.clone();
            let s = self.client.clone();
            let lower = self.lower.clone();
            on(Point::Park, move || {
                let parks = crate::conflicts::list(&s).unwrap();
                assert_eq!(parks.len(), 1);
                id.set(parks[0].id.clone()).unwrap();
                fs::write(s.dir().join("noted.toml"), lower).unwrap();
                after();
            });
            original
        }

        fn check_original(&self, id: &str) {
            let status = crate::status(&self.client).unwrap();
            assert!(
                status
                    .parked
                    .iter()
                    .any(|m| m.id == id && m.path == self.path)
            );
            assert_eq!(read_conflict(&self.client, id).unwrap().local, self.draft);
            // Optional CLI assertion in a workspace run with the current executable built.
            if let Some(exe) = std::env::var_os("NOTED_TEST_CLI") {
                let output = std::process::Command::new(exe)
                    .arg("--store")
                    .arg(self.client.dir())
                    .args(["conflicts", "list", "--json"])
                    .output()
                    .unwrap();
                assert!(output.status.success());
                assert_eq!(
                    serde_json::from_slice::<Vec<crate::Parked>>(&output.stdout).unwrap(),
                    status.parked
                );
            }
        }
    }

    #[test]
    fn refused_park_retries_server_marker_then_attributes_local_or_empty_scan() {
        for elsewhere in [true, false] {
            let race = Race::new(elsewhere);
            let (state, bases, mut working) = agreed_and_working(&race.client);
            let server = race.peer.0.list().unwrap();
            working.insert(DocPath::config(), race.lower.clone());
            let client = race.client.clone();
            let id = race.lower_at_park(move || {
                on(Point::MarkerGet, move || no_transients(&client));
            });
            let error = sync(&race.client, &race.peer, &options()).unwrap_err();
            assert!(
                HOOK.take().is_none(),
                "retry never fetched the server marker"
            );
            if let Some(p) = &race.elsewhere {
                assert!(
                    matches!(error, SyncError::Inconsistent {path, needs: 2, server: false} if path == *p)
                );
            } else {
                assert!(
                    matches!(error, SyncError::Store(StoreError::NeedsSchema {path, needs: 2, states: 1}) if path == race.path)
                );
            }
            assert_eq!(agreed_and_working(&race.client), (state, bases, working));
            assert_eq!(race.peer.0.list().unwrap(), server);
            no_transients(&race.client);
            race.check_original(id.get().unwrap());
            assert!(race.peer.0.inconsistent_docs().unwrap().is_empty());
            assert!(
                noted_core::ops::raise_schema(&race.peer.0, "test")
                    .unwrap()
                    .is_none()
            );
            let bad = race.client.inconsistent_docs().unwrap();
            assert_eq!(
                bad.into_iter().map(|(p, _)| p).collect::<Vec<_>>(),
                race.elsewhere.iter().cloned().collect::<Vec<_>>()
            );
            assert_eq!(
                noted_core::ops::raise_schema(&race.client, "test")
                    .unwrap()
                    .is_some(),
                elsewhere
            );
            if elsewhere {
                assert!(
                    sync(&race.client, &race.peer, &options())
                        .unwrap()
                        .pending
                        .is_empty()
                );
                assert_eq!(race.client.list().unwrap(), race.peer.0.list().unwrap());
                race.check_original(id.get().unwrap());
            }
        }
    }

    #[test]
    fn successful_retry_reports_both_publications_of_the_same_draft() {
        let race = Race::new(false);
        let (marker, _) = race.peer.0.read(&DocPath::config()).unwrap().unwrap();
        let s = race.client.clone();
        let id = race.lower_at_park(move || {
            on(Point::MarkerGet, move || {
                no_transients(&s);
                fs::write(s.dir().join("noted.toml"), marker).unwrap();
            });
        });
        let done = sync(&race.client, &race.peer, &options()).unwrap();
        assert_eq!(done.parked.len(), 2);
        assert_eq!(done.parked[0].id, *id.get().unwrap());
        assert_ne!(done.parked[0].id, done.parked[1].id);
        assert_eq!(done.parked, conflicts(&race.client).unwrap());
        for park in done.parked {
            race.check_original(&park.id);
        }
    }

    #[test]
    fn replaced_draft_and_original_id_survive_each_detach_boundary() {
        for stop in [Point::Refused, Point::Unlinked, Point::MarkerGet] {
            // A restart can fail the initial scan before recovery. Interrupt clear
            // after its first unlink in precisely that case.
            let race = Race::new(stop == Point::Unlinked);
            let mut replacement = sample_todo();
            replacement.body = "a newer edit\n".into();
            let newer = replacement.to_bytes();
            let path = race.client.dir().join(race.path.as_str());
            let bytes = newer.clone();
            let original = race.lower_at_park(move || {
                on(Point::Refused, move || {
                    fs::write(path, bytes).unwrap();
                    INTERRUPT.set(Some(stop));
                });
            });
            let (state, bases, mut working) = agreed_and_working(&race.client);
            assert!(sync(&race.client, &race.peer, &options()).is_err());
            assert_eq!(
                race.client.state_dir().join(INTENT).exists(),
                stop == Point::Refused
            );
            assert_eq!(race.client.pull_stage().exists(), stop != Point::MarkerGet);
            working.insert(DocPath::config(), race.lower.clone());
            working.insert(race.path.clone(), newer);
            let s = Store::open(race.client.dir()).unwrap();
            let error = sync(&s, &race.peer, &options()).unwrap_err();
            if let Some(elsewhere) = &race.elsewhere {
                assert!(
                    matches!(error, SyncError::Inconsistent {path, needs: 2, server:false} if path == *elsewhere)
                );
            } else {
                assert!(
                    matches!(error, SyncError::Store(StoreError::NeedsSchema {path, needs: 2, states: 1}) if path == race.path)
                );
            }
            no_transients(&s);
            assert_eq!(agreed_and_working(&s), (state, bases, working));
            race.check_original(original.get().unwrap());
        }
    }

    #[test]
    fn repaired_marker_after_refusal_replans_against_the_current_feed() {
        const CHILD: &str = "NOTED_TEST_REFUSAL_CRASH_DIR";
        const EXIT: i32 = 74;
        if let Some(dir) = std::env::var_os(CHILD) {
            let root = std::path::PathBuf::from(dir);
            let s = Store::open(&root.join("client")).unwrap();
            let peer = Peer(Store::open(&root.join("server")).unwrap());
            let lower = fs::read(root.join("original-marker")).unwrap();
            let marker = s.dir().join("noted.toml");
            let stop = if std::env::var_os("NOTED_TEST_AFTER_UNLINK").is_some() {
                Point::Unlinked
            } else {
                Point::Refused
            };
            on(Point::Park, move || {
                fs::write(marker, lower).unwrap();
                on(stop, || std::process::exit(EXIT));
            });
            sync(&s, &peer, &options()).unwrap();
            panic!("did not reach {stop:?}");
        }
        for stop in [Point::Refused, Point::Unlinked] {
            for live_matches_result in [false, true] {
                let race = Race::new(false);
                let s = &race.client;
                let root = s.dir().parent().unwrap();
                let (state, bases, _) = agreed_and_working(s);
                fs::write(root.join("original-marker"), &race.lower).unwrap();
                let mut child = std::process::Command::new(std::env::current_exe().unwrap());
                child.args(["--exact", "engine::checkpoint::tests::repaired_marker_after_refusal_replans_against_the_current_feed"]).env(CHILD, root).env_remove("NOTED_TEST_AFTER_UNLINK");
                if stop == Point::Unlinked {
                    child.env("NOTED_TEST_AFTER_UNLINK", "1");
                }
                let exit = child.output().unwrap();
                assert_eq!(
                    exit.status.code(),
                    Some(EXIT),
                    "{}",
                    String::from_utf8_lossy(&exit.stdout)
                );

                assert_eq!(s.state_dir().join(INTENT).exists(), stop == Point::Refused);
                assert!(s.state_dir().join(PAYLOAD).exists() && !s.pull_receipt().exists());
                let staged = fs::read(s.pull_stage()).unwrap();
                assert_eq!(s.read(&race.path).unwrap().unwrap().0, race.draft);
                let parks = conflicts(s).unwrap();
                assert_eq!(parks.len(), 1);
                let id = &parks[0].id;
                if stop == Point::Refused {
                    let cp: Checkpoint = state::read_json(&s.state_dir().join(INTENT))
                        .unwrap()
                        .unwrap();
                    assert_eq!(cp.published_park(s).unwrap().unwrap().meta.id, *id);
                }
                let marker = race.peer.0.read(&DocPath::config()).unwrap().unwrap().0;
                fs::write(s.dir().join("noted.toml"), marker).unwrap();
                // Even a later working copy identical to the staged result is not a receipt.
                let working = if live_matches_result {
                    fs::write(s.dir().join(race.path.as_str()), &staged).unwrap();
                    staged
                } else {
                    race.draft.clone()
                };
                race.peer
                    .0
                    .write(&race.path, &bases[&race.path], Expect::Any, "test")
                    .unwrap();
                let reopened = Store::open(s.dir()).unwrap();
                let (after, confirmed, _) = agreed_and_working(&reopened);
                assert_eq!((after, confirmed), (state, bases));
                let tree = file_tree(root);
                let preview = sync(
                    &Store::open_for_preview(s.dir()).unwrap(),
                    &race.peer,
                    &SyncOptions {
                        dry_run: true,
                        ..options()
                    },
                )
                .unwrap();
                assert_eq!(file_tree(root), tree);
                assert_eq!(
                    preview.actions,
                    [crate::SyncAction {
                        path: race.path.clone(),
                        kind: ActionKind::Pushed
                    }]
                );
                let done = sync(&reopened, &race.peer, &options()).unwrap();
                assert_eq!(done.actions, preview.actions);
                assert!(done.parked.is_empty() && preview.parked.is_empty());
                if stop == Point::Refused {
                    let old_park = Path::new(noted_core::config::STATE_DIR)
                        .join("conflicts")
                        .join(id);
                    assert!(
                        done.recovery.contains(&old_park) && preview.recovery.contains(&old_park)
                    );
                }
                assert_eq!(reopened.read(&race.path).unwrap().unwrap().0, working);
                assert_eq!(race.peer.0.read(&race.path).unwrap().unwrap().0, working);
                assert_eq!(
                    state::read_base(&reopened, &race.path).unwrap().unwrap(),
                    working
                );
                assert_eq!(conflicts(&reopened).unwrap(), parks);
                race.check_original(id);
                no_transients(&reopened);
            }
        }
    }

    #[test]
    fn recovery_of_uninstalled_park_replans_refused_install_in_preview_and_on_disk() {
        let race = Race::new(false);
        let original = race.lower_at_park(|| INTERRUPT.set(Some(Point::Park)));
        assert!(sync(&race.client, &race.peer, &options()).is_err());
        let before = agreed_and_working(&race.client);
        for dry_run in [true, false] {
            let s = if dry_run {
                Store::open_for_preview(race.client.dir())
            } else {
                Store::open(race.client.dir())
            }
            .unwrap();
            let tree = file_tree(s.dir());
            let client = s.clone();
            on(Point::ItemGet, move || {
                if !dry_run {
                    no_transients(&client);
                }
            });
            let error = sync(
                &s,
                &race.peer,
                &SyncOptions {
                    dry_run,
                    ..options()
                },
            )
            .unwrap_err();
            assert!(
                HOOK.take().is_none(),
                "recovery did not replan the feed change"
            );
            assert!(
                matches!(error, SyncError::Store(StoreError::NeedsSchema {path, needs: 2, states: 1}) if path == race.path)
            );
            if dry_run {
                assert_eq!(file_tree(s.dir()), tree);
            } else {
                no_transients(&s);
            }
            assert_eq!(agreed_and_working(&s), before);
        }
        race.check_original(original.get().unwrap());
    }

    #[test]
    fn matching_live_result_without_receipt_still_needs_schema_admission() {
        let race = Race::new(false);
        INTERRUPT.set(Some(Point::Park));
        assert!(sync(&race.client, &race.peer, &options()).is_err());
        let s = &race.client;
        let cp: Checkpoint = state::read_json(&s.state_dir().join(INTENT))
            .unwrap()
            .unwrap();
        let park = cp.published_park(s).unwrap().unwrap();
        let result = fs::read(s.pull_stage()).unwrap();
        fs::write(s.dir().join(race.path.as_str()), &result).unwrap();
        assert!(!s.pull_receipt().exists());
        let (state, bases, mut working) = agreed_and_working(s);
        let marker = s.dir().join("noted.toml");
        let lower = race.lower.clone();
        on(Point::RecoverWrite, move || {
            fs::write(marker, lower).unwrap()
        });
        let error = sync(s, &race.peer, &options()).unwrap_err();
        assert!(
            matches!(error, SyncError::Inconsistent {path, needs: 2, server: false} if path == race.path)
        );
        working.insert(DocPath::config(), race.lower.clone());
        assert_eq!(agreed_and_working(s), (state, bases, working));
        no_transients(s);
        race.check_original(&park.meta.id);
    }

    #[test]
    fn matching_receipt_adopts_even_after_local_marker_and_live_item_are_replaced() {
        let race = Race::new(false);
        INTERRUPT.set(Some(Point::Local));
        assert!(sync(&race.client, &race.peer, &options()).is_err());
        let id = conflicts(&race.client).unwrap()[0].id.clone();
        assert!(race.client.pull_receipt().exists());
        let live = sample_todo().to_bytes();
        fs::write(race.client.dir().join(race.path.as_str()), &live).unwrap();
        fs::write(race.client.dir().join("noted.toml"), &race.lower).unwrap();
        let reopened = Store::open(race.client.dir()).unwrap();
        INTERRUPT.set(Some(Point::State)); // observe recovery before any feed or push
        assert!(sync(&reopened, &race.peer, &options()).is_err());
        let remote = race.peer.0.read(&race.path).unwrap().unwrap();
        assert_eq!(
            state::read_base(&reopened, &race.path).unwrap().unwrap(),
            remote.0
        );
        assert_eq!(
            state::SyncState::load(&reopened).unwrap().unwrap().docs[&race.path].hash,
            remote.1
        );
        assert_eq!(reopened.read(&race.path).unwrap().unwrap().0, live);
        race.check_original(&id);
    }

    #[test]
    fn process_exit_around_marker_adoption_resumes_the_raise() {
        use std::path::PathBuf;
        const CHILD: &str = "NOTED_TEST_MARKER_CRASH_DIR";
        const EXIT: i32 = 73;
        let points = [
            Point::Park,
            Point::Local,
            Point::Sent,
            Point::Base,
            Point::State,
            Point::Unlinked,
        ];
        if let Some(root) = std::env::var_os(CHILD) {
            let root = PathBuf::from(root);
            let client = Store::open(&root.join("client")).unwrap();
            let peer = Peer(Store::open(&root.join("server")).unwrap());
            let name = std::env::var("NOTED_TEST_MARKER_POINT").unwrap();
            let point = points
                .into_iter()
                .find(|p| format!("{p:?}") == name)
                .unwrap();
            on(point, || std::process::exit(EXIT)); // skip every destructor, including lock guards
            sync(&client, &peer, &options()).unwrap();
            panic!("did not reach {point:?}");
        }
        for push in [false, true] {
            for point in points {
                if (push && matches!(point, Point::Park | Point::Local))
                    || (!push && point == Point::Sent)
                {
                    continue;
                }
                let root = tempfile::tempdir().unwrap();
                let peer = Peer(Store::init(&root.path().join("server"), "test").unwrap());
                let mut item = sample_todo();
                let p = DocPath::item(&item.id);
                let old = item.to_bytes();
                peer.0.write(&p, &old, Expect::Absent, "test").unwrap();
                let client = clone_store(&peer, &root.path().join("client"), "test").unwrap();
                let marker = DocPath::config();
                let (lower, _) = client.read(&marker).unwrap().unwrap();
                let source = if push { &client } else { &peer.0 };
                noted_core::ops::edit_stages(
                    source,
                    &item.id,
                    noted_core::ops::StagesEdit::SetNote {
                        stage: "s60001".into(),
                        note: Some("one\ntwo".into()),
                    },
                    Expect::Hash(Hash::of(&old)),
                    "test",
                )
                .unwrap();
                let (raised, _) = source.read(&marker).unwrap().unwrap();
                let child = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "engine::checkpoint::tests::process_exit_around_marker_adoption_resumes_the_raise"])
                    .env(CHILD, root.path()).env("NOTED_TEST_MARKER_POINT", format!("{point:?}")).output().unwrap();
                assert_eq!(
                    child.status.code(),
                    Some(EXIT),
                    "{point:?}: {}",
                    String::from_utf8_lossy(&child.stdout)
                );
                let client = Store::open(client.dir()).unwrap();
                let peer = Peer(Store::open(peer.0.dir()).unwrap());
                let dest = if push { &peer.0 } else { &client };
                assert_eq!(
                    dest.config().unwrap().schema,
                    if point == Point::Park { 1 } else { 2 }
                );
                assert_eq!(dest.read(&p).unwrap().unwrap().0, old);
                assert_eq!(
                    client.pull_receipt().exists(),
                    !push
                        && matches!(
                            point,
                            Point::Local | Point::Base | Point::State | Point::Unlinked
                        )
                );
                let base_written = matches!(point, Point::Base | Point::State | Point::Unlinked);
                let state_written = matches!(point, Point::State | Point::Unlinked);
                assert_eq!(
                    state::read_base(&client, &marker).unwrap().as_ref(),
                    Some(if base_written { &raised } else { &lower })
                );
                assert_eq!(
                    state::SyncState::load(&client).unwrap().unwrap().docs[&marker].hash,
                    Hash::of(if state_written { &raised } else { &lower })
                );
                let (b, h) = client.read(&p).unwrap().unwrap();
                item = Item::parse(&b).unwrap();
                item.body = "edited after interruption\n".into();
                client
                    .write(&p, &item.to_bytes(), Expect::Hash(h), "test")
                    .unwrap();
                let report = sync(&client, &peer, &options()).unwrap();
                assert!(report.pending.is_empty() && report.parked.is_empty());
                assert_eq!(client.list().unwrap(), peer.0.list().unwrap());
                let result = Item::parse(&client.read(&p).unwrap().unwrap().0).unwrap();
                assert_eq!(result.body, item.body);
                assert_eq!(
                    result.todo.unwrap().stages[0].note.as_deref(),
                    Some("one\ntwo")
                );
                assert_eq!(state::read_base(&client, &marker).unwrap().unwrap(), raised);
                no_transients(&client);
                assert!(sync(&client, &peer, &options()).unwrap().actions.is_empty());
            }
        }
    }

    fn scenario(point: Option<Point>, conflict: bool, subsequent_edit: bool) -> Outcome {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("noted.toml"),
            include_bytes!("../../../../tests/fixtures/store-basic/noted.toml"),
        )
        .unwrap();
        let peer = Peer(Store::open(dir.path()).unwrap());
        let mut item = Item::parse(include_bytes!(
            "../../../../tests/fixtures/store-basic/items/01M6DN6WYECRE402J5P3RY7C9J.md"
        ))
        .unwrap();
        let p = DocPath::item(&item.id);
        item.body = "b\na\na\n".into();
        let base = item.to_bytes();
        let write = |s: &Store, p: &DocPath, b: &[u8]| s.write(p, b, Expect::Any, "edit").unwrap();
        write(&peer.0, &p, &base);
        let client = clone_store(&peer, &dir.path().join("client"), "laptop").unwrap();
        let opts = SyncOptions {
            actor: "laptop".into(),
            dry_run: false,
            blobs: BlobPolicy::Eager,
        };
        let mut local = item.clone();
        local.body = "L\na\na\n".into();
        item.body = "b\na\n".into();
        if conflict {
            local.title = "local title".into();
            item.title = "phone title".into();
        }
        let local = local.to_bytes();
        let remote = item.to_bytes();
        write(&client, &p, &local);
        write(&peer.0, &p, &remote);
        let events = DocPath::events(&item.id);
        write(&client, &events, b"\xff\n");
        write(&peer.0, &events, b"log\n");
        INTERRUPT.set(point);
        assert_eq!(sync(&client, &peer, &opts).is_err(), point.is_some());
        let first_parks = conflicts(&client).unwrap();
        let read = |s: &Store, p: &DocPath| s.read(p).unwrap().unwrap().0;
        if let Some(point) = point {
            assert!(client.state_dir().join(INTENT).exists());
            let old_state = state::SyncState::load(&client).unwrap().unwrap().docs[&p].hash;
            assert_eq!(
                old_state,
                Hash::of(if point == Point::State {
                    &remote
                } else {
                    &base
                })
            );
            let saved = state::read_base(&client, &p).unwrap().unwrap();
            assert_eq!(
                saved,
                if matches!(point, Point::Base | Point::State) {
                    remote.clone()
                } else {
                    base.clone()
                }
            );
            if point == Point::Park {
                assert_eq!(read(&client, &p), local);
            }
        }
        if subsequent_edit {
            let mut merged = Item::parse(&read(&client, &p)).unwrap();
            assert_eq!(merged.body, "L\na\n");
            merged.title = "changed while interrupted".into();
            write(&client, &p, &merged.to_bytes());
        }
        let reopened = Store::open(client.dir()).unwrap();
        sync(&reopened, &peer, &opts).unwrap();
        assert_eq!(conflicts(&reopened).unwrap(), first_parks);
        let result = Item::parse(&read(&reopened, &p)).unwrap();
        assert_eq!(result.body, "L\na\n");
        if subsequent_edit {
            assert_eq!(result.title, "changed while interrupted");
        }
        assert_eq!(reopened.list().unwrap(), peer.0.list().unwrap());
        let docs = reopened
            .list()
            .unwrap()
            .into_iter()
            .map(|(p, _)| {
                let b = read(&reopened, &p);
                assert_eq!(b, read(&peer.0, &p));
                (p, b)
            })
            .collect();
        let parked = conflicts(&reopened)
            .unwrap()
            .into_iter()
            .map(|m| {
                let c = read_conflict(&reopened, &m.id).unwrap();
                (c.local, c.remote)
            })
            .collect::<Vec<_>>();
        assert_eq!(parked.len(), usize::from(conflict));
        if conflict {
            assert_eq!(parked[0], (local, remote));
        }
        Outcome { docs, parked }
    }

    #[test]
    fn resume_after_parking_local_merge_base_or_state() {
        for conflict in [false, true] {
            let baseline = scenario(None, conflict, false);
            for point in [Point::Park, Point::Local, Point::Base, Point::State] {
                assert_eq!(
                    scenario(Some(point), conflict, false),
                    baseline,
                    "{point:?}"
                );
            }
        }
    }

    #[test]
    fn edit_after_local_merge_before_base_is_preserved() {
        for conflict in [false, true] {
            assert_eq!(
                scenario(Some(Point::Local), conflict, true),
                scenario(None, conflict, true)
            );
        }
    }

    #[test]
    fn uninstalled_plan_does_not_claim_an_outside_writers_journal_entry() {
        let dir = tempfile::tempdir().unwrap();
        let peer = Peer(Store::init(&dir.path().join("server"), "test").unwrap());
        let path = DocPath::events(&ItemId::generate());
        peer.0.write(&path, b"", Expect::Absent, "seed").unwrap();
        let client = clone_store(&peer, &dir.path().join("client"), "test").unwrap();
        let opts = SyncOptions {
            actor: "test".into(),
            dry_run: false,
            blobs: BlobPolicy::Lazy,
        };
        peer.0
            .write(&path, b"remote", Expect::Any, "phone")
            .unwrap();
        INTERRUPT.set(Some(Point::Park));
        assert!(sync(&client, &peer, &opts).is_err());
        client.write(&path, b"remote", Expect::Any, "test").unwrap();
        client.write(&path, b"", Expect::Any, "test").unwrap();
        let preview = sync(
            &client,
            &peer,
            &SyncOptions {
                dry_run: true,
                ..opts.clone()
            },
        )
        .unwrap();
        assert_eq!((preview.pulled, preview.pushed), (1, 0));
        assert_eq!(
            sync(&client, &peer, &opts).unwrap().actions,
            preview.actions
        );
        assert_eq!(client.read(&path).unwrap().unwrap().0, b"remote");
    }

    #[test]
    fn missing_write_slot_is_not_an_installation_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let peer = Peer(Store::init(&dir.path().join("server"), "test").unwrap());
        let client = clone_store(&peer, &dir.path().join("client"), "test").unwrap();
        let p = DocPath::workflow("simple").unwrap();
        let old = peer.0.read(&p).unwrap().unwrap().0;
        let new = [old.as_slice(), b"# server edit\n"].concat();
        peer.0.write(&p, &new, Expect::Any, "edit").unwrap();
        let journal = client.state_dir().join("changes.jsonl");
        let prior = fs::read(&journal).unwrap();
        let opts = SyncOptions {
            actor: "test".into(),
            dry_run: false,
            blobs: BlobPolicy::Lazy,
        };
        // An orphaned matching receipt from an earlier pull cannot attest to this one.
        fs::write(client.pull_receipt(), Hash::of(&new).as_bytes()).unwrap();
        INTERRUPT.set(Some(Point::Park));
        assert!(sync(&client, &peer, &opts).is_err()); // prepared but not installed
        assert_eq!(fs::read(client.pull_stage()).unwrap(), new);
        assert_eq!(fs::read(&journal).unwrap(), prior);
        assert_eq!(client.read(&p).unwrap().unwrap().0, old);
        assert!(!client.pull_receipt().exists());
        fs::remove_file(client.pull_stage()).unwrap();
        let intent = client.state_dir().join(INTENT);
        let checkpoint = fs::read(&intent).unwrap();
        let copies = client
            .state_dir()
            .join("conflicts/unacknowledged")
            .join(p.as_str());
        let wrong = Peer(Store::init(&dir.path().join("wrong"), "other").unwrap());
        assert!(matches!(
            sync(&client, &wrong, &opts),
            Err(SyncError::WrongStore { .. })
        ));
        let preview = sync(
            &client,
            &peer,
            &SyncOptions {
                dry_run: true,
                ..opts.clone()
            },
        )
        .unwrap();
        assert_eq!((preview.pulled, preview.pushed), (1, 0));
        assert_eq!(fs::read(&intent).unwrap(), checkpoint);
        assert_eq!(fs::read(&journal).unwrap(), prior);
        assert!(!copies.exists());
        let done = sync(&client, &peer, &opts).unwrap();
        assert_eq!(done.actions, preview.actions);
        assert_eq!(done.recovery, preview.recovery);
        for bytes in [&old, &new] {
            assert_eq!(
                fs::read(copies.join(Hash::of(bytes).to_string())).unwrap(),
                *bytes
            );
        }
        assert_eq!(peer.0.read(&p).unwrap().unwrap().0, new);
        assert_eq!(client.read(&p).unwrap().unwrap().0, new);
        assert!(sync(&client, &peer, &opts).unwrap().actions.is_empty());
    }

    #[test]
    fn checked_noop_receipt_belongs_to_the_plan_that_requested_it() {
        for legacy in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let peer = Peer(Store::init(&dir.path().join("server"), "test").unwrap());
            let path = DocPath::workflow("simple").unwrap();
            let client = clone_store(&peer, &dir.path().join("client"), "test").unwrap();
            let live = client.dir().join(path.as_str());
            let base = fs::read_to_string(&live).unwrap();
            let remote = base.replace("Done", "Ready");
            let local = remote.replace("Simple", "Checklist");
            let planned = noted_core::merge3(
                path.kind(),
                Some(base.as_bytes()),
                local.as_bytes(),
                remote.as_bytes(),
            )
            .bytes;
            client
                .write(&path, &planned, Expect::Any, "editor")
                .unwrap();
            peer.0
                .write(&path, remote.as_bytes(), Expect::Any, "other")
                .unwrap();
            let journal = client.state_dir().join("changes.jsonl");
            let before = fs::read(&journal).unwrap();
            let opts = SyncOptions {
                actor: "test".into(),
                dry_run: false,
                blobs: BlobPolicy::Lazy,
            };
            INTERRUPT.set(Some(if legacy { Point::Park } else { Point::Local }));
            assert!(sync(&client, &peer, &opts).is_err());
            assert_eq!(fs::read(journal).unwrap(), before);
            if legacy {
                let intent = client.state_dir().join(INTENT);
                let mut old: serde_json::Value = state::read_json(&intent).unwrap().unwrap();
                old["step"]["Install"]
                    .as_object_mut()
                    .unwrap()
                    .remove("expects_receipt");
                state::write_json(&intent, &old).unwrap();
                fs::write(client.pull_receipt(), Hash::of(&planned).as_bytes()).unwrap();
            } else {
                assert_eq!(
                    fs::read(client.pull_receipt()).unwrap(),
                    Hash::of(&planned).as_bytes()
                );
            }
            fs::write(&live, &base).unwrap();
            fs::write(client.pull_stage(), &planned).unwrap(); // even a matching slot cannot override a receipt
            let report = sync(&client, &peer, &opts).unwrap();
            let expected = if legacy { &remote } else { &base };
            assert_eq!(fs::read(live).unwrap(), expected.as_bytes());
            assert_eq!(peer.0.read(&path).unwrap().unwrap().0, expected.as_bytes());
            let copies = client.dir().join(report.recovery.first().unwrap());
            assert_eq!(
                fs::read(copies.join(Hash::of(&planned).to_string())).unwrap(),
                planned
            );
            assert!(sync(&client, &peer, &opts).unwrap().actions.is_empty());
        }
    }

    #[test]
    #[cfg(unix)]
    fn stale_install_slot_preserves_workflow_edits_and_published_park() {
        let opts = SyncOptions {
            actor: "pull-test".into(),
            dry_run: false,
            blobs: BlobPolicy::Lazy,
        };
        for confirmed in [false, true] {
            for live_version in ["parked", "reverted", "changed"] {
                let dir = tempfile::tempdir().unwrap();
                let peer = Peer(Store::init(&dir.path().join("server"), "test").unwrap());
                let client = clone_store(&peer, &dir.path().join("client"), "test").unwrap();
                let path = DocPath::workflow("simple").unwrap();
                let live = client.dir().join(path.as_str());
                let base = fs::read_to_string(&live).unwrap();
                let draft = format!(
                    "# handwritten draft\n{}",
                    base.replace("Done", "Local done")
                );
                let remote = base.replace("Done", "Remote done");
                client
                    .write(&path, draft.as_bytes(), Expect::Any, "editor")
                    .unwrap();
                peer.0
                    .write(&path, remote.as_bytes(), Expect::Any, "phone")
                    .unwrap();
                if confirmed {
                    fail_journal_append(dir.path(), &client);
                } else {
                    // Same boundary as an installing rename denied after publishing the park.
                    INTERRUPT.set(Some(Point::Park));
                    assert!(sync(&client, &peer, &opts).is_err());
                }
                let (park, planned) =
                    match state::read_json::<Checkpoint>(&client.state_dir().join(INTENT))
                        .unwrap()
                        .unwrap()
                        .step
                    {
                        Step::Install {
                            parked: Some(id),
                            result: Some(hash),
                            ..
                        } => (id, hash),
                        _ => panic!("missing parked write plan"),
                    };
                if confirmed {
                    assert_eq!(fs::read(client.pull_receipt()).unwrap(), planned.as_bytes());
                } else {
                    assert!(!client.pull_receipt().exists());
                    assert_eq!(Hash::of(&fs::read(client.pull_stage()).unwrap()), planned);
                }
                let working = match live_version {
                    "parked" => draft.clone(),
                    "reverted" => base.clone(),
                    _ => format!(
                        "# later outside edit\n{}",
                        base.replace("Simple", "Renamed")
                    ),
                };
                fs::write(&live, &working).unwrap();
                fs::write(client.pull_stage(), b"unrelated obsolete slot").unwrap();

                let before = file_tree(dir.path()); // includes both stores, journals and private files
                let preview = sync(
                    &Store::open_for_preview(client.dir()).unwrap(),
                    &peer,
                    &SyncOptions {
                        dry_run: true,
                        ..opts.clone()
                    },
                )
                .unwrap();
                assert_eq!(file_tree(dir.path()), before);
                let done = sync(&Store::open(client.dir()).unwrap(), &peer, &opts).unwrap();
                assert_eq!(preview.actions, done.actions);
                assert_eq!(preview.recovery, done.recovery);
                let expected = if confirmed {
                    working.as_bytes().to_vec()
                } else {
                    noted_core::merge3(
                        path.kind(),
                        Some(base.as_bytes()),
                        working.as_bytes(),
                        remote.as_bytes(),
                    )
                    .bytes
                };
                assert_eq!(
                    fs::read(&live).unwrap(),
                    expected,
                    "receipt={confirmed}, live={live_version}"
                );
                assert_eq!(peer.0.read(&path).unwrap().unwrap().0, expected);
                assert!(!client.pull_stage().exists() && !client.pull_receipt().exists());
                assert!(sync(&client, &peer, &opts).unwrap().actions.is_empty());
                assert_eq!(fs::read(live).unwrap(), expected);
                let root = Path::new(noted_core::config::STATE_DIR).join("conflicts");
                assert!(done.recovery.contains(&root.join(&park)));
                let parked = read_conflict(&client, &park).unwrap();
                assert_eq!(
                    (parked.local, parked.remote),
                    (draft.into_bytes(), remote.as_bytes().to_vec())
                );
                assert_eq!(conflicts(&client).unwrap().len(), 1);
                let copies = root.join("unacknowledged").join(path.as_str());
                assert!(done.recovery.contains(&copies));
                for candidate in [&base, &remote, &working] {
                    let file = client
                        .dir()
                        .join(&copies)
                        .join(Hash::of(candidate.as_bytes()).to_string());
                    assert_eq!(fs::read(file).unwrap(), candidate.as_bytes());
                }
            }
        }
    }

    #[cfg(unix)]
    fn file_tree(root: &Path) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut dirs = vec![root.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path)
                } else {
                    files.insert(path.clone(), fs::read(path).unwrap());
                }
            }
        }
        files
    }

    #[test]
    fn legacy_pull_preserves_ambiguous_empty_and_absent_versions() {
        let dir = tempfile::tempdir().unwrap();
        let peer = Peer(Store::init(&dir.path().join("server"), "test").unwrap());
        let path = DocPath::events(&ItemId::generate());
        let client = clone_store(&peer, &dir.path().join("client"), "test").unwrap();
        let opts = SyncOptions {
            actor: "test".into(),
            dry_run: false,
            blobs: BlobPolicy::Lazy,
        };
        peer.0.write(&path, b"", Expect::Absent, "phone").unwrap();
        Checkpoint::prepare(
            &client,
            client.config().unwrap().id,
            &path,
            Some(b""),
            Step::Pull {
                result: Some(Hash::of(b"")),
                since: client.head_seq(),
                parked: None,
            },
        )
        .unwrap();
        let copies = client
            .state_dir()
            .join("conflicts/unacknowledged")
            .join(path.as_str());
        let preview = sync(
            &client,
            &peer,
            &SyncOptions {
                dry_run: true,
                ..opts.clone()
            },
        )
        .unwrap();
        assert!(!copies.exists());
        assert_eq!(
            sync(&client, &peer, &opts).unwrap().actions,
            preview.actions
        );
        assert_eq!(fs::read(copies.join("absent")).unwrap(), b"");
        assert_eq!(
            fs::read(copies.join(Hash::of(b"").to_string())).unwrap(),
            b""
        );
        assert!(sync(&client, &peer, &opts).unwrap().actions.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn interrupted_pull_delete_keeps_saves_through_open_workflow_inode() {
        let opts = SyncOptions {
            actor: "pull-test".into(),
            dry_run: false,
            blobs: BlobPolicy::Lazy,
        };
        for recreated in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let peer = Peer(Store::init(&dir.path().join("server"), "test").unwrap());
            let p = DocPath::workflow("simple").unwrap();
            let client = clone_store(&peer, &dir.path().join("client"), "test").unwrap();
            let live = client.dir().join(p.as_str());
            let old = fs::read(&live).unwrap();
            let mut writer = fs::OpenOptions::new().append(true).open(&live).unwrap();
            peer.0.delete(&p, Expect::Any, "server").unwrap();
            fail_journal_append(dir.path(), &client);
            assert!(!live.exists());
            writer.write_all(b"# saved through open fd\n").unwrap();
            let changed = [old.as_slice(), b"# saved through open fd\n"].concat();
            let other = [old.as_slice(), b"# recreated live\n"].concat();
            if recreated {
                fs::write(&live, &other).unwrap();
            }
            let preview = sync(
                &Store::open_for_preview(client.dir()).unwrap(),
                &peer,
                &SyncOptions {
                    dry_run: true,
                    ..opts.clone()
                },
            )
            .unwrap();
            assert_eq!(fs::read(client.pull_stage()).unwrap(), changed);
            let copy = client.dir().join(preview.recovery.first().unwrap());
            assert!(!copy.exists());
            let report = sync(&Store::open(client.dir()).unwrap(), &peer, &opts).unwrap();
            assert_eq!(preview.recovery, report.recovery);
            assert_eq!(preview.actions, report.actions);
            assert_eq!(fs::read(&copy).unwrap(), changed);
            assert_eq!(
                client.read(&p).unwrap().map(|d| d.0),
                recreated.then_some(other)
            );
            writer.write_all(b"# later save\n").unwrap();
            assert_eq!(
                fs::read(copy).unwrap(),
                [changed.as_slice(), b"# later save\n"].concat()
            );
            assert!(sync(&client, &peer, &opts).unwrap().actions.is_empty());
        }
    }

    #[cfg(unix)]
    fn fail_journal_append(root: &std::path::Path, client: &Store) -> Vec<u8> {
        // Make the journal the only sync output large enough to hit the child's file limit.
        let filler = DocPath::events(&ItemId::generate());
        client
            .write(&filler, b"padding", Expect::Any, &"a".repeat(9000))
            .unwrap();
        client.delete(&filler, Expect::Any, "test").unwrap();
        let journal = client.state_dir().join("changes.jsonl");
        let old = fs::read(&journal).unwrap();
        assert!(old.len() > 8192);
        // Pipe stdout/stderr: an inherited CI log can itself exceed the file size limit.
        let child = std::process::Command::new("sh")
            .args(["-c", "trap '' XFSZ && ulimit -f 8 && exec \"$@\"", "sh"])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "engine::checkpoint::tests::journal_append_failure_then_outside_reversion",
            ])
            .env("NOTED_TEST_PULL_LIMIT_ROOT", root)
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        assert_eq!(fs::read(journal).unwrap(), old);
        old
    }

    #[test]
    #[cfg(unix)]
    fn journal_append_failure_then_outside_reversion() {
        const ROOT: &str = "NOTED_TEST_PULL_LIMIT_ROOT";
        let opts = SyncOptions {
            actor: "pull-test".into(),
            dry_run: false,
            blobs: BlobPolicy::Lazy,
        };
        if let Some(root) = std::env::var_os(ROOT) {
            let root = std::path::PathBuf::from(root);
            let peer = Peer(Store::open(&root.join("server")).unwrap());
            let client = Store::open(&root.join("client")).unwrap();
            assert!(sync(&client, &peer, &opts).is_err());
            return;
        }
        for (before, after) in [
            (Some(b"old".as_slice()), Some(b"new".as_slice())),
            (None, Some(b"")),
            (Some(b""), None),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let peer = Peer(Store::init(&dir.path().join("server"), "test").unwrap());
            let p = DocPath::events(&ItemId::generate());
            if let Some(before) = before {
                peer.0.write(&p, before, Expect::Absent, "seed").unwrap();
            }
            let client = clone_store(&peer, &dir.path().join("client"), "test").unwrap();
            let journal = client.state_dir().join("changes.jsonl");
            if let Some(after) = after {
                peer.0.write(&p, after, Expect::Any, "edit").unwrap();
            } else {
                peer.0.delete(&p, Expect::Any, "edit").unwrap();
            }
            let old_journal = fail_journal_append(dir.path(), &client);
            assert_eq!(client.read(&p).unwrap().map(|(b, _)| b).as_deref(), after);
            let live = client.dir().join(p.as_str());
            match before {
                Some(b) => fs::write(live, b).unwrap(),
                None => fs::remove_file(live).unwrap(),
            }
            let preview = Store::open_for_preview(client.dir()).unwrap();
            let predicted = sync(
                &preview,
                &peer,
                &SyncOptions {
                    dry_run: true,
                    ..opts.clone()
                },
            )
            .unwrap();
            assert!(client.state_dir().join(INTENT).exists());
            assert_eq!(predicted.pushed, 1);
            assert_eq!(predicted.pulled, 0);
            assert_eq!(fs::read(&journal).unwrap(), old_journal);
            let client = Store::open(client.dir()).unwrap();
            let report = sync(&client, &peer, &opts).unwrap();
            assert_eq!(report.actions, predicted.actions);
            assert_eq!(peer.0.read(&p).unwrap().map(|(b, _)| b).as_deref(), before);
            assert!(sync(&client, &peer, &opts).unwrap().actions.is_empty());
        }
    }

    // An item of level 3 is a note with a repository resource (`git`); no op makes one yet, so
    // the test puts it on disk by hand.
    const LEVEL_THREE_PATH: &str = "items/01JF3Z8K4T9XQ2M7N5P6R8S0VW.md";
    const LEVEL_THREE: &str = "+++\nid = \"01JF3Z8K4T9XQ2M7N5P6R8S0VW\"\nkind = \"note\"\ntitle = \"Where the design lives\"\nposition = \"k\"\ncreated = \"2026-12-14T09:30:00Z\"\nupdated = \"2026-12-14T09:40:00Z\"\n\n[[resources]]\nid = \"r4m7qa\"\ngit = \"git@example.org:team/noted_rs.git\"\n+++\n\nA note.\n";

    // `sync` checks the store once at its start. A doc of level 3 that appears after that check
    // is in the plan of the push and is refused there, as a doc of level 2 is (`Race`). Three
    // layers stop it (the entry scan of `push`, its check of the local schema before any blob is
    // sent, and the `preflight` of `push_path`) and all give this same error, so the test does not
    // tell them apart: removing any one of them leaves it passing.
    #[test]
    fn a_level_three_item_that_appears_during_a_sync_is_refused_and_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let peer = Peer(Store::init(&dir.path().join("server"), "test").unwrap());
        let (_, seen) = peer.0.read(&DocPath::config()).unwrap().unwrap();
        noted_core::ops::set_columns(&peer.0, &["work".into()], Expect::Hash(seen), "test")
            .unwrap();
        let mut item = sample_todo();
        let path = DocPath::item(&item.id);
        peer.0
            .write(&path, &item.to_bytes(), Expect::Absent, "test")
            .unwrap();
        let client = clone_store(&peer, &dir.path().join("client"), "test").unwrap();
        assert_eq!(client.config().unwrap().schema, 2);
        // The server changes the item, so that the pull fetches it: the hook runs there.
        item.title = "remote title".into();
        peer.0
            .write(&path, &item.to_bytes(), Expect::Any, "test")
            .unwrap();
        let reserved = DocPath::parse(LEVEL_THREE_PATH).unwrap();
        let live = client.dir().join(LEVEL_THREE_PATH);
        on(Point::ItemGet, move || {
            fs::write(live, LEVEL_THREE).unwrap()
        });
        let server = peer.0.list().unwrap();

        let error = sync(&client, &peer, &options()).unwrap_err();

        assert!(HOOK.take().is_none(), "the hook did not run");
        assert!(
            matches!(&error, SyncError::Inconsistent { path, needs: 3, server: false } if *path == reserved),
            "{error}"
        );
        assert_eq!(client.config().unwrap().schema, 2);
        assert_eq!(peer.0.read(&reserved).unwrap(), None);
        assert_eq!(peer.0.list().unwrap(), server);
    }
}
