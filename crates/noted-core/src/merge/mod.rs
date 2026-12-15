//! Three-way merge of docs (§7.3). Pure and total: it reads no file and never fails.

// Stub of WP-00: WP-40 implements this directory and removes this attribute.
#![allow(unused_variables, dead_code)]

pub mod item;
pub mod jsonl;
pub mod toml;

use serde::{Deserialize, Serialize};

use crate::path::DocKind;

/// The result of a merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    /// The merged doc.
    pub bytes: Vec<u8>,
    /// What both sides changed differently; for each the remote value is in `bytes`.
    pub conflicts: Vec<Conflict>,
}

/// One thing that both sides changed differently. The remote value won.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// What it is about: a key such as `title` or `todo.stages[k3f9qz].status`, `body`, or
    /// `*` for the whole doc (a version that does not parse).
    pub key: String,
    /// The local value as text; `None` when the local side removed it.
    pub local: Option<String>,
    /// The remote value as text; `None` when the remote side removed it.
    pub remote: Option<String>,
}

/// Merges the local and the remote version of a doc that both descend from `base`.
/// `base == None` is treated as an empty base.
///
/// Laws: `merge3(k, b, x, b) == x`, `merge3(k, b, b, y) == y`, `merge3(k, b, x, x) == x`, each
/// without conflicts.
pub fn merge3(kind: DocKind, base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Merged {
    todo!()
}
