//! Compare all dependencies of a core operation under the same lock as its mutations.

use std::collections::BTreeSet;

use super::{Change, Expect, Store, StoreError, invalid};
use crate::{DocPath, Hash};

/// One distinct path in an operation's read set, with its exact observed version.
#[derive(Debug, Clone)]
pub struct BatchDoc {
    /// The path whose version must still match.
    pub path: DocPath,
    /// Hash of the observed bytes, or `None` for observed absence.
    pub expected: Option<Hash>,
    /// What to do if all preconditions hold.
    pub action: BatchAction,
}

/// The action associated with an operation's path precondition.
#[derive(Debug, Clone)]
pub enum BatchAction {
    /// Check this dependency without changing or journaling it.
    Check,
    /// Install these exact validated bytes.
    Write(Vec<u8>),
    /// Remove this document.
    Delete,
}

impl Store {
    /// Reads a fallible journal head before starting a topology-sensitive planning scan.
    pub fn plan_head(&self) -> Result<u64, StoreError> {
        self.transaction(|journal, _| Ok(journal.head))
    }

    /// Commits an operation or returns `Ok(None)` if a concurrent writer invalidated its scan.
    /// A stale path returns `Stale` first. Changes correspond to non-check actions in input order.
    pub fn apply_batch(
        &self,
        expected_head: Option<u64>,
        docs: &[BatchDoc],
        actor: &str,
    ) -> Result<Option<Vec<Change>>, StoreError> {
        self.transaction(|journal, file| {
            // The common item/event pair needs no full directory-position table.
            let mut names = super::fsio::ExactNames::for_bulk(docs.len() > 2);
            let mut paths = BTreeSet::new();
            let mut mutations = Vec::new();
            for doc in docs {
                if !paths.insert(&doc.path) {
                    return Err(invalid(&doc.path, "duplicate path in operation"));
                }
                let expect = doc.expected.map_or(Expect::Absent, Expect::Hash);
                let bytes = match &doc.action {
                    BatchAction::Check => {
                        self.check_doc(&doc.path, expect, None, &mut names)?;
                        continue;
                    }
                    BatchAction::Write(bytes) => Some(bytes.as_slice()),
                    BatchAction::Delete => None,
                };
                self.validate_mutation(&doc.path, bytes)?;
                let checked = self.check_doc(&doc.path, expect, bytes.map(Hash::of), &mut names)?;
                mutations.push((checked, bytes));
            }
            if expected_head.is_some_and(|seq| seq != journal.head) {
                return Ok(None);
            }
            self.check_schema(
                mutations
                    .iter()
                    .filter_map(|(doc, bytes)| bytes.map(|b| (doc.path, b))),
            )?;
            if let [(doc, bytes)] = mutations.as_slice() {
                return Ok(Some(vec![doc.apply(self, journal, file, *bytes, actor)?]));
            }
            super::operation::commit(self, journal, file, &mutations, actor, &mut names)?;
            let changes = mutations
                .iter()
                .map(|(doc, _)| doc.result(journal, actor))
                .collect();
            Ok(Some(changes))
        })
    }
}
