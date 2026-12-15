//! One in-flight path, protected by the device-state lock. The payload is always the exact
//! remote base to adopt, never the proposed local merge. Publish it before the descriptor;
//! retire the descriptor first so an orphaned payload is harmless.

use std::fs::{self, File};

use noted_core::store::fsio::write_atomic;
use noted_core::{DocPath, Hash, ItemId, Store};
use serde::{Deserialize, Serialize};

use super::{ActionKind, Run, SyncError, hash};
use crate::state::{self, invalid, optional};

const INTENT: &str = "sync/inflight.json";
const PAYLOAD: &str = "sync/inflight.bytes";

#[derive(Serialize, Deserialize)]
pub(super) enum Step {
    // Between staging and confirming the conditional local write.
    Pull {
        result: Option<Hash>,
        since: u64,
        parked: Option<String>,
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
}

#[derive(Serialize, Deserialize)]
pub(super) struct Checkpoint {
    store_id: ItemId,
    path: DocPath,
    target: Option<Hash>,
    step: Step,
}

impl Checkpoint {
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
        self.step = Step::Adopt;
        state::write_json(&store.state_dir().join(INTENT), self)
    }

    pub(super) fn clear(store: &Store) -> Result<(), SyncError> {
        optional(fs::remove_file(store.state_dir().join(INTENT)))?;
        optional(fs::remove_file(store.state_dir().join(PAYLOAD)))?;
        Ok(())
    }

    pub(super) fn cancel(&self, store: &Store) -> Result<(), SyncError> {
        if let Step::Pull {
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
        let applied = match &cp.step {
            Step::Adopt => true,
            Step::PushSince { remote, seq }
                if *remote == self.state.remote && *seq == self.state.last_seq =>
            {
                match same_timeline_head {
                    Some(head) => self.observed_push(&cp, *seq, head)?,
                    None => false,
                }
            }
            Step::Push | Step::PushSince { .. } => false,
            Step::Pull {
                result,
                since,
                parked,
            } => {
                // A later edit may have replaced the result (even with the original bytes).
                // The coalesced change feed would hide our intermediate write in that case.
                let live = hash(&self.local(&cp.path)?);
                if live == *result
                    || state::observed(self.store, &cp.path, *since, *result)?.is_some()
                {
                    true
                } else if let Some(id) = parked {
                    self.resume_park(id, &cp, live, *result)?
                } else {
                    false
                }
            }
        };
        if matches!(cp.step, Step::Push | Step::PushSince { .. }) {
            // Save the complete original precondition: a future return to that version can
            // let a delayed conditional request succeed even after a retry was acknowledged.
            self.preserve(&cp.path, self.base_bytes(&cp.path)?.as_deref())?;
            let live = self.local(&cp.path)?;
            if hash(&live) != cp.target {
                self.preserve(&cp.path, live.as_ref().map(|(b, _)| b.as_slice()))?;
            }
            if !applied {
                let position = match &cp.step {
                    Step::PushSince { remote, seq }
                        if same_timeline_head.is_some()
                            && remote == &self.state.remote
                            && *seq == self.state.last_seq =>
                    {
                        Some((remote.clone(), *seq))
                    }
                    _ => None,
                };
                // Publish before freeing the shared slot. An empty feed only says "not yet".
                self.remember(&cp.path, position, cp.target)?;
            }
        }
        if applied {
            let bytes = cp
                .target
                .map(|h| {
                    let path = dir.join(PAYLOAD);
                    let bytes = state::bounded(File::open(&path)?, &path)?;
                    if Hash::of(&bytes) != h {
                        return Err(invalid(&path, "checkpoint payload hash mismatch"));
                    }
                    Ok(bytes)
                })
                .transpose()?;
            if !self.opts.dry_run {
                cp.confirm(self.store)?;
            }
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
        id: &str,
        cp: &Checkpoint,
        live: Option<Hash>,
        result: Option<Hash>,
    ) -> Result<bool, SyncError> {
        let record = match crate::conflicts::content(self.store, id) {
            Ok(record) => record,
            Err(SyncError::NoSuchConflict(_)) => return Ok(false), // interrupted before publication
            Err(e) => return Err(e),
        };
        if live != Some(record.meta.local) {
            return Ok(false);
        }
        let path = &cp.path;
        let merged = noted_core::merge3(
            path.kind(),
            self.base_bytes(path)?.as_deref(),
            &record.local,
            &record.remote,
        );
        let h = Hash::of(&merged.bytes);
        if path != &record.meta.path || cp.target != Some(record.meta.remote) || Some(h) != result {
            return Err(invalid(
                &self.store.state_dir().join(INTENT),
                "parked merge does not match checkpoint",
            ));
        }
        if self.opts.dry_run {
            self.projected.insert(path.clone(), Some((merged.bytes, h)));
        } else {
            match self.store.write(
                path,
                &merged.bytes,
                noted_core::Expect::Hash(record.meta.local),
                &self.opts.actor,
            ) {
                Ok(_) => (),
                Err(noted_core::StoreError::Stale { .. }) => return Ok(false),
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
        step: Step::Pull {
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
    Local,
    Base,
    State,
}

#[cfg(test)]
thread_local! { pub(super) static INTERRUPT: std::cell::Cell<Option<Point>> = const { std::cell::Cell::new(None) }; }

#[inline]
pub(super) fn check(_point: Point) -> Result<(), SyncError> {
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
            Ok(self.0.read(p).unwrap())
        }
        fn put_doc(&self, p: &DocPath, b: &[u8], e: Expect) -> Result<proto::Written, RemoteError> {
            let c = self.0.write(p, b, e, "laptop").unwrap();
            Ok(proto::Written {
                seq: c.seq,
                hash: c.hash,
            })
        }
        fn delete_doc(&self, _: &DocPath, _: Expect) -> Result<proto::Written, RemoteError> {
            unreachable!("scenario only writes items and events")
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
}
