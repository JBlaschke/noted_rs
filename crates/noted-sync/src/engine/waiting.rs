//! Unacknowledged conditional writes can outlive the single crash-recovery slot.

use std::collections::BTreeMap;

use noted_core::store::fsio::write_atomic;
use noted_core::{DocPath, Hash, ItemId, Store, limits};
use serde::{Deserialize, Serialize};

use super::{Run, SyncError};
use crate::state::{self, SyncState};

const FILE: &str = "sync/unacknowledged.json";

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Attempt {
    store_id: ItemId,
    // None for a legacy attempt or after a change of timeline. Never infer authorship then.
    position: Option<(String, u64)>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    expected: Option<Hash>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    target: Option<Hash>,
}

pub(super) type Waiting = BTreeMap<DocPath, Vec<Attempt>>;

pub(super) fn load(store: &Store) -> Result<Waiting, SyncError> {
    let file = store.state_dir().join(FILE);
    let waiting: Waiting = state::read_json(&file)?.unwrap_or_default();
    if waiting
        .values()
        .any(|attempts| attempts.is_empty() || attempts.len() > limits::MAX_SYNC_ROUNDS as usize)
    {
        return Err(state::invalid(
            &file,
            "invalid count of unacknowledged writes for a path",
        ));
    }
    Ok(waiting)
}

pub(super) fn pending<'a>(
    waiting: &'a Waiting,
    state: Option<&'a SyncState>,
) -> impl Iterator<Item = &'a DocPath> {
    waiting.iter().filter_map(move |(path, attempts)| {
        let base = state.and_then(|s| s.docs.get(path)).map(|doc| doc.hash);
        attempts.iter().any(|a| a.expected == base).then_some(path)
    })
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

    pub(super) fn finish_rescan(&mut self) -> Result<(), SyncError> {
        // None of the old positions describes the new timeline. The complete rescan has
        // already applied §7.2, saving any working copy it displaced before the write.
        for path in self.waiting.keys() {
            let local = self.local(path)?;
            self.preserve(path, local.as_ref().map(|(b, _)| b.as_slice()))?;
        }
        self.waiting.clear();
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

    pub(super) fn observe_attempt(
        &self,
        path: &DocPath,
        seq: Option<u64>,
        hash: Option<Hash>,
        bytes: Option<&[u8]>,
    ) -> Result<bool, SyncError> {
        let Some(attempts) = self.waiting.get(path) else {
            return Ok(false);
        };
        if !attempts.iter().any(|a| a.target == hash) {
            return Ok(false);
        }
        // Even a match that cannot be attributed (e.g. its precondition no longer holds)
        // can be displaced by a normal merge and push. Preserve it without changing §7.2.
        self.preserve_match(path, bytes)?;
        Ok(self
            .confirmation_cursor(path, hash)
            .is_some_and(|since| seq.is_some_and(|n| n > since)))
    }

    // A journal revision after this cursor, on this timeline, can confirm the target.
    pub(super) fn confirmation_cursor(&self, path: &DocPath, hash: Option<Hash>) -> Option<u64> {
        self.waiting
            .get(path)?
            .iter()
            .filter_map(|attempt| {
                let (url, since) = attempt.position.as_ref()?;
                (attempt.store_id == self.state.store_id
                    && attempt.expected == self.base_hash(path)
                    && attempt.target == hash
                    && *url == self.state.remote)
                    .then_some(*since)
            })
            .min()
    }

    pub(super) fn at_risk(&self, path: &DocPath, remote: Option<Hash>) -> bool {
        self.waiting.get(path).into_iter().flatten().any(|a| {
            a.expected == self.base_hash(path) || a.target == remote || a.position.is_none()
        })
    }

    pub(super) fn settled(&mut self, path: &DocPath, hash: Option<Hash>) -> Result<(), SyncError> {
        if let Some(attempts) = self.waiting.get_mut(path) {
            let old = attempts.len();
            // A success for T does not acknowledge a different outstanding target U. Its
            // precondition can become true again if the user pushes a reversion to B.
            attempts.retain(|a| a.position.is_some() && a.target != hash);
            if attempts.len() == old {
                return Ok(());
            }
            if attempts.is_empty() {
                self.waiting.remove(path);
            }
            self.save_waiting()?;
        }
        Ok(())
    }

    // A match establishes identical bytes, not who wrote them. Save both versions before
    // adopting the match can let the next conditional push replace the remote version.
    pub(super) fn preserve_match(
        &self,
        path: &DocPath,
        remote: Option<&[u8]>,
    ) -> Result<(), SyncError> {
        if !self.opts.dry_run {
            self.preserve(path, remote)?;
            let local = self.local(path)?;
            let working = local.as_ref().map(|(b, _)| b.as_slice());
            if working != remote {
                self.preserve(path, working)?;
            }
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
