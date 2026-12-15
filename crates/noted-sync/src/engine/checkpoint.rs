//! One in-flight path, protected by the device-state lock. The payload is always the exact
//! remote base to adopt, never the proposed local merge. Publish it before the descriptor;
//! retire the descriptor first so an orphaned payload is harmless.

use std::fs::{self, File};
use std::io::{BufRead, BufReader};

use noted_core::store::fsio::write_atomic;
use noted_core::{Change, DocPath, Hash, ItemId, Store};
use serde::{Deserialize, Serialize};

use super::{Run, SyncError, fetch, hash};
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
    // The request may have committed, even if no response was received.
    Push,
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
    pub(super) fn recover(&mut self) -> Result<(), SyncError> {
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
            Step::Push => hash(&fetch(self.remote, &cp.path, self.state.store_id)?) == cp.target,
            Step::Pull { result, since, .. } => {
                // A later edit may have replaced the result (even with the original bytes).
                // The coalesced change feed would hide our intermediate write in that case.
                hash(&self.local(&cp.path)?) == *result
                    || journaled(self.store, &cp.path, *since, *result)?
            }
        };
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
            cp.cancel(self.store)?;
        }
        Ok(())
    }
}

fn journaled(
    store: &Store,
    p: &DocPath,
    since: u64,
    result: Option<Hash>,
) -> Result<bool, SyncError> {
    let head = store.plan_head()?;
    if head <= since {
        return Ok(false);
    }
    let path = store.state_dir().join("changes.jsonl");
    let mut reader = BufReader::new(File::open(&path)?);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? != 0 {
        let change: Change = serde_json::from_slice(&line).map_err(|e| invalid(&path, e))?;
        if change.seq > since && change.path == *p && change.hash == result {
            return Ok(true);
        }
        if change.seq >= head {
            break;
        }
        line.clear();
    }
    Ok(false)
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
