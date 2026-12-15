//! Unacknowledged conditional writes can outlive the single crash-recovery slot.

use std::collections::BTreeMap;

use noted_core::store::fsio::write_atomic;
use noted_core::{DocPath, Hash, ItemId, Store, limits};
use serde::{Deserialize, Serialize};

use super::{Run, SyncError};
use crate::state;

const FILE: &str = "sync/unacknowledged.json";

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Attempt {
    store_id: ItemId,
    // None for a legacy attempt or after a change of timeline. Never infer authorship then.
    position: Option<(String, u64)>,
    expected: Option<Hash>,
    target: Option<Hash>,
}

pub(super) type Waiting = BTreeMap<DocPath, Vec<Attempt>>;

pub(super) fn load(store: &Store) -> Result<Waiting, SyncError> {
    Ok(state::read_json(&store.state_dir().join(FILE))?.unwrap_or_default())
}

impl Run<'_> {
    fn save_waiting(&self) -> Result<(), SyncError> {
        if !self.opts.dry_run {
            let path = self.store.state_dir().join(FILE);
            if self.waiting.is_empty() {
                state::optional(std::fs::remove_file(path))?;
            } else {
                state::write_json(&path, &self.waiting)?;
            }
        }
        Ok(())
    }

    pub(super) fn invalidate_positions(&mut self) -> Result<(), SyncError> {
        for attempt in self.waiting.values_mut().flatten() {
            attempt.position = None;
        }
        self.save_waiting()
    }

    pub(super) fn remember(
        &mut self,
        path: &DocPath,
        position: Option<(String, u64)>,
        target: Option<Hash>,
    ) -> Result<(), SyncError> {
        let attempt = Attempt {
            store_id: self.state.store_id,
            expected: self.base_hash(path),
            position,
            target,
        };
        let attempts = self.waiting.entry(path.clone()).or_default();
        // Retries with the same original condition and target share the earliest cursor.
        if attempts.iter().any(|old| {
            old.store_id == attempt.store_id
                && old.expected == attempt.expected
                && old.target == target
                && old.position.as_ref().map(|(url, _)| url)
                    == attempt.position.as_ref().map(|(url, _)| url)
        }) {
            return Ok(());
        }
        if attempts.len() >= limits::MAX_SYNC_ROUNDS as usize {
            attempts.remove(0);
        }
        attempts.push(attempt);
        self.save_waiting()
    }

    pub(super) fn matches_attempt(
        &self,
        path: &DocPath,
        seq: Option<u64>,
        hash: Option<Hash>,
    ) -> bool {
        self.waiting.get(path).into_iter().flatten().any(|a| {
            a.store_id == self.state.store_id
                && a.expected == self.base_hash(path)
                && a.target == hash
                && a.position.as_ref().is_some_and(|(url, since)| {
                    *url == self.state.remote && seq.is_some_and(|n| n > *since)
                })
        })
    }

    pub(super) fn retire(&mut self, path: &DocPath) -> Result<(), SyncError> {
        if self.waiting.remove(path).is_some() {
            self.save_waiting()?;
        }
        Ok(())
    }

    // Protocol v1 has hashes, not request IDs. An independent identical write, overlapping
    // requests, or a return to the original precondition can make attribution impossible.
    // A content-addressed preimage also represents absence; it survives disposal of sync/.
    pub(super) fn preserve(&self, path: &DocPath, bytes: Option<&[u8]>) -> Result<(), SyncError> {
        if !self.opts.dry_run {
            let name = bytes.map_or_else(|| "absent".into(), |b| Hash::of(b).to_string());
            let file = self
                .store
                .state_dir()
                .join("conflicts/unacknowledged")
                .join(path.as_str())
                .join(name);
            write_atomic(&file, bytes.unwrap_or_default())?;
        }
        Ok(())
    }
}
