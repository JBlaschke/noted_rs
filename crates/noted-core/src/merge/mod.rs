//! Three-way merge of docs (§7.3). Pure and total: it reads no file and never fails.

mod config;
pub mod item;
pub mod jsonl;
mod needs;
mod stage_order;
pub mod toml;

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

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
    merge_lines: fn(&str, &str, &str) -> Option<String>,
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
    match merge_lines(b, l, r) {
        Some(text) => Some(text),
        None => {
            conflicts.push(Conflict {
                key: key.into(),
                local: local.map(str::to_owned),
                remote: remote.map(str::to_owned),
            });
            remote.map(str::to_owned)
        }
    }
}

fn diff_lines(base: &str, local: &str, remote: &str) -> Option<String> {
    diffy::merge(base, local, remote).ok()
}

#[derive(PartialEq, Eq)]
struct LineEdit<'a> {
    base: Range<usize>,
    replacement: &'a str,
}

fn lines_with_offsets(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_inclusive('\n').scan(0, |offset, line| {
        let start = *offset;
        *offset += line.len();
        Some((start, line))
    })
}

// Dropping lines with no possible partner leaves exactly the same index-pair
// alignments. Keep their original byte offsets so the gaps retain their exact text.
fn anchored_edits<'a>(
    base: &str,
    base_lines: &HashSet<&str>,
    side: &'a str,
) -> Option<Vec<LineEdit<'a>>> {
    let side_lines: HashSet<_> = side.split_inclusive('\n').collect();
    let old: Vec<_> = lines_with_offsets(base)
        .filter(|(_, line)| side_lines.contains(line))
        .collect();
    let new: Vec<_> = lines_with_offsets(side)
        .filter(|(_, line)| base_lines.contains(line))
        .collect();
    let partners = if old.iter().map(|p| p.1).eq(new.iter().map(|p| p.1)) {
        // All shared occurrences match in order (including zero for wholesale
        // replacements). Every maximum alignment must use every one of them.
        None
    } else {
        Some(unique_partners(&old, &new)?)
    };
    let mut edits = Vec::new();
    let (mut b, mut s) = (0, 0);
    for (i, (offset, line)) in old.into_iter().enumerate() {
        let Some(j) = partners.as_ref().map_or(Some(i), |p| p[i]) else {
            continue;
        };
        let side_offset = new[j].0;
        if b != offset || s != side_offset {
            edits.push(LineEdit {
                base: b..offset,
                replacement: &side[s..side_offset],
            });
        }
        b = offset + line.len();
        s = side_offset + line.len();
    }
    if b != base.len() || s != side.len() {
        edits.push(LineEdit {
            base: b..base.len(),
            replacement: &side[s..],
        });
    }
    Some(edits)
}

fn unique_partners(old: &[(usize, &str)], new: &[(usize, &str)]) -> Option<Vec<Option<usize>>> {
    // If the entire shorter sequence survives, every maximum alignment uses
    // all its lines. Forward/backward greedy matches bound each partner; equal
    // bounds prove uniqueness, even with long runs of repeated lines.
    let old_is_shorter = old.len() <= new.len();
    let (short, long) = if old_is_shorter {
        (old, new)
    } else {
        (new, old)
    };
    let mut forward = long.iter().enumerate();
    let earliest: Option<Vec<_>> = short
        .iter()
        .map(|(_, line)| forward.find(|(_, p)| p.1 == *line).map(|(j, _)| j))
        .collect();
    if let Some(earliest) = earliest {
        let mut reverse = long.iter().enumerate().rev();
        let mut partners = vec![None; old.len()];
        for (i, j) in earliest.into_iter().enumerate().rev() {
            if reverse.find(|(_, p)| p.1 == short[i].1)?.0 != j {
                return None;
            }
            let (b, s) = if old_is_shorter { (i, j) } else { (j, i) };
            partners[b] = Some(s);
        }
        return Some(partners);
    }
    unique_patch_partners(old, new)
}

// Ask Myers for one maximum alignment; its choice of edit script alone cannot
// tell us which physical line survived. Request full context to enumerate its pairs.
fn unique_patch_partners(
    old: &[(usize, &str)],
    new: &[(usize, &str)],
) -> Option<Vec<Option<usize>>> {
    let original: String = old.iter().map(|p| p.1).collect();
    let modified: String = new.iter().map(|p| p.1).collect();
    let patch = diffy::DiffOptions::new()
        .set_context_len(old.len().max(new.len()))
        .create_patch(&original, &modified);
    let mut partners = Vec::with_capacity(old.len());
    let mut j = 0;
    let mut matches = 0;
    for line in patch.hunks().iter().flat_map(|h| h.lines()) {
        match line {
            diffy::Line::Context(_) => {
                partners.push(Some(j));
                j += 1;
                matches += 1;
            }
            diffy::Line::Delete(_) => partners.push(None),
            diffy::Line::Insert(_) => j += 1,
        }
    }

    // A competing alignment of length L skips at most old.len()-L old and
    // new.len()-L new lines. Every prefix of its path is inside that diagonal
    // band. For each prefix maximize (matched pairs, used a non-candidate pair):
    // different skip orders with the same pairs are not different alignments.
    let mut row = vec![(0, false); new.len() + 1];
    for (i, (_, line)) in old.iter().enumerate() {
        let start = (i + 1).saturating_sub(old.len() - matches).max(1);
        let end = (i + 1 + new.len() - matches).min(new.len());
        let mut diagonal = row[start - 1];
        let mut left = (0, false);
        for col in start..=end {
            let above = row[col];
            left = left.max(above);
            if *line == new[col - 1].1 {
                left = left.max((diagonal.0 + 1, diagonal.1 || partners[i] != Some(col - 1)));
            }
            row[col] = left;
            diagonal = above;
        }
    }
    (row[new.len()] == (matches, false)).then_some(partners)
}

fn note_lines(base: &str, local: &str, remote: &str) -> Option<String> {
    let base_lines: HashSet<_> = base.split_inclusive('\n').collect();
    let (Some(mut edits), Some(remote_edits)) = (
        anchored_edits(base, &base_lines, local),
        anchored_edits(base, &base_lines, remote),
    ) else {
        return diff_lines(base, local, remote);
    };
    edits.extend(remote_edits);
    edits.sort_by_key(|e| (e.base.start, e.base.end));
    edits.dedup();
    let mut ambiguous_insertion = false;
    for pair in edits.windows(2) {
        let (first, next) = (&pair[0].base, &pair[1].base);
        if first == next || first.end > next.start {
            // Incompatible replacements of the same base text (in particular two
            // wholesale rewrites). Report the original remote note, never a partial merge.
            return None;
        }
        if first.end == next.start && (first.is_empty() || next.is_empty()) {
            // At a replacement boundary the placement of an insertion can be ambiguous.
            ambiguous_insertion = true;
        }
    }
    if ambiguous_insertion {
        return diff_lines(base, local, remote);
    }
    let mut text = String::new();
    let mut offset = 0;
    for edit in edits {
        text.push_str(&base[offset..edit.base.start]);
        text.push_str(edit.replacement);
        offset = edit.base.end;
    }
    text.push_str(&base[offset..]);
    Some(text)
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

    fn text(
        &mut self,
        key: &str,
        v: Versions<Option<&str>>,
        merge_lines: fn(&str, &str, &str) -> Option<String>,
    ) -> Option<String> {
        merge_text(
            &format!("{}{key}", self.prefix),
            v.base.flatten(),
            v.local,
            v.remote,
            merge_lines,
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
