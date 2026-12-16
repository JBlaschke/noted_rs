//! Three-way merge of docs (§7.3). Pure and total: it reads no file and never fails.

mod config;
pub mod item;
pub mod jsonl;
mod needs;
mod stage_order;
pub mod toml;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::limits::MAX_DOC_BYTES;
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
    if local == remote || Some(remote) == base {
        return clean(local);
    }
    if Some(local) == base {
        return clean(remote);
    }
    let merged = match kind {
        DocKind::Item => item::merge(base, local, remote),
        DocKind::Config | DocKind::Workflow => toml::merge(kind, base, local, remote),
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

#[derive(Clone, Copy)]
struct Versions<T> {
    base: Option<T>,
    local: T,
    remote: T,
}

impl<T> Versions<T> {
    fn try_map<U, E>(self, f: impl Fn(T) -> Result<U, E>) -> Result<Versions<U>, E> {
        Ok(Versions {
            base: self.base.map(&f).transpose()?,
            local: f(self.local)?,
            remote: f(self.remote)?,
        })
    }

    fn map<U>(self, f: impl Fn(T) -> U) -> Versions<U> {
        Versions {
            base: self.base.map(&f),
            local: f(self.local),
            remote: f(self.remote),
        }
    }

    fn iter(self) -> impl Iterator<Item = T> {
        self.base.into_iter().chain([self.local, self.remote])
    }
}

struct Fields<'a> {
    prefix: &'a str,
    conflicts: &'a mut Vec<Conflict>,
}

impl Fields<'_> {
    fn scalar<T: Copy + PartialEq + Serialize>(&mut self, key: &str, v: Versions<T>) -> T {
        self.formatted(key, v, scalar_text)
    }

    fn formatted<T: Copy + PartialEq>(
        &mut self,
        key: &str,
        v: Versions<T>,
        text: impl Fn(T) -> Option<String>,
    ) -> T {
        choose(
            v.base,
            v.local,
            v.remote,
            |a, b| a == b,
            || {
                self.conflicts.push(Conflict {
                    key: format!("{}{key}", self.prefix),
                    local: text(v.local),
                    remote: text(v.remote),
                });
            },
        )
    }

    fn optional<'v, T: PartialEq + Serialize>(
        &mut self,
        key: &str,
        v: Versions<Option<&'v T>>,
    ) -> Option<&'v T> {
        self.scalar(key, v.with_absence())
    }

    fn extra(&mut self, v: Versions<&::toml::Table>) -> ::toml::Table {
        toml::merge_keys(self.prefix, v.base, v.local, v.remote, self.conflicts)
    }

    fn text(&mut self, key: &str, v: Versions<Option<&str>>) -> Option<String> {
        merge_text(
            &format!("{}{key}", self.prefix),
            v.base.flatten(),
            v.local,
            v.remote,
            self.conflicts,
        )
    }
}

impl<T: Copy> Versions<Option<T>> {
    // An absent ancestor has no optional keys. Thus an addition on one side
    // and absence on the other is always a clean addition, even on creation.
    fn with_absence(self) -> Self {
        Self {
            base: Some(self.base.flatten()),
            ..self
        }
    }
}

// All the known item fields merged by the scalar rule serialize as strings or null.
fn scalar_text<T: Serialize>(value: T) -> Option<String> {
    serde_json::to_value(value)
        .ok()?
        .as_str()
        .map(str::to_owned)
}

// Visit each identity once, in output order. Removed-vs-edited is explicitly
// edit-wins for entries; fields within surviving entries use the scalar rule.
fn entries<T: Clone>(
    key: &str,
    v: Versions<&[T]>,
    id: fn(&T) -> &str,
    same: fn(&T, &T) -> bool,
    merge: fn(Versions<&T>, &mut Fields<'_>) -> T,
    conflicts: &mut Vec<Conflict>,
) -> Vec<T> {
    let maps = v.map(|list| {
        list.iter()
            .map(|entry| (id(entry), entry))
            .collect::<BTreeMap<_, _>>()
    });
    let mut out = Vec::new();
    for entry in v
        .remote
        .iter()
        .chain(v.local.iter().filter(|e| !maps.remote.contains_key(id(e))))
    {
        let id = id(entry);
        let base = maps.base.as_ref().and_then(|m| m.get(id)).copied();
        match (maps.local.get(id), maps.remote.get(id)) {
            (Some(&l), Some(&r)) if base.is_some_and(|b| same(b, l)) => out.push(r.clone()),
            (Some(&l), Some(&r)) if base.is_some_and(|b| same(b, r)) => out.push(l.clone()),
            (Some(&local), Some(&remote)) => {
                let prefix = format!("{key}[{id}].");
                out.push(merge(
                    Versions {
                        base,
                        local,
                        remote,
                    },
                    &mut Fields {
                        prefix: &prefix,
                        conflicts,
                    },
                ));
            }
            _ if base.is_none_or(|b| !same(b, entry)) => out.push(entry.clone()),
            _ => (),
        }
    }
    out
}
