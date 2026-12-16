//! Three-way merge of docs (§7.3). Pure and total: it reads no file and never fails.

mod config;
pub mod item;
pub mod jsonl;
mod needs;
mod stage_order;
pub mod toml;

use serde::{Deserialize, Serialize};

use crate::config::StoreConfig;
use crate::limits::MAX_DOC_BYTES;
use crate::path::DocKind;
use crate::workflow::Workflow;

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
    if local == remote || Some(remote) == base {
        return clean(local);
    }
    if Some(local) == base {
        return clean(remote);
    }
    let merged = match kind {
        DocKind::Item => item::merge(base, local, remote),
        DocKind::Config => toml::merge(base, local, remote, StoreConfig::parse),
        DocKind::Workflow => toml::merge(base, local, remote, Workflow::parse),
        DocKind::Events => jsonl::merge(base, local, remote),
        DocKind::BlobMeta => return clean(remote),
    };
    if merged.bytes.len() as u64 > MAX_DOC_BYTES {
        return unmergeable(local, remote);
    }
    merged
}

fn clean(bytes: &[u8]) -> Merged {
    Merged {
        bytes: bytes.to_vec(),
        conflicts: Vec::new(),
    }
}

/// Optional Markdown uses empty text for diffing, but a deletion is still absent in a conflict.
fn merge_text(
    key: &str,
    base: Option<&str>,
    local: Option<&str>,
    remote: Option<&str>,
    conflicts: &mut Vec<Conflict>,
) -> Option<String> {
    let (b, l, r) = (
        base.unwrap_or_default(),
        local.unwrap_or_default(),
        remote.unwrap_or_default(),
    );
    if l == r || l == b {
        return remote.map(str::to_owned);
    }
    if r == b {
        return local.map(str::to_owned);
    }
    match diffy::merge(b, l, r) {
        Ok(text) => Some(text),
        Err(_) => {
            conflicts.push(Conflict {
                key: key.into(),
                local: local.map(str::to_owned),
                remote: remote.map(str::to_owned),
            });
            remote.map(str::to_owned)
        }
    }
}

fn unmergeable(local: &[u8], remote: &[u8]) -> Merged {
    Merged {
        bytes: remote.to_vec(),
        conflicts: vec![Conflict {
            key: "*".into(),
            local: Some(String::from_utf8_lossy(local).into_owned()),
            remote: Some(String::from_utf8_lossy(remote).into_owned()),
        }],
    }
}

/// The scalar rule, also used for optional keys (where absence is itself a value).
fn choose<T: Copy>(
    base: Option<T>,
    local: T,
    remote: T,
    equal: impl Fn(T, T) -> bool,
    conflict: impl FnOnce(),
) -> T {
    if equal(local, remote) || base.is_some_and(|b| equal(b, local)) {
        return remote;
    }
    if base.is_some_and(|b| equal(b, remote)) {
        return local;
    }
    conflict();
    remote
}
