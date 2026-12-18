//! The index: an in-memory view of all items for browsing, todo lists, links and search
//! (§5.4). It is built from a store and holds no reference to it.

use std::collections::{BTreeMap, HashMap};

pub mod board;
pub use board::{Board, Column, LabelUse};
pub mod items;
pub use items::{DueFilter, ItemFilter, ItemRow, ItemRows, ItemSort, ItemState, Preset};
pub mod links;
pub mod search;
pub mod todos;
pub mod tree;

use serde::{Deserialize, Serialize};

use crate::hash::Hash;
use crate::id::ItemId;
use crate::item::{FormatError, Kind};
use crate::path::DocPath;
use crate::position::PosKey;
use crate::store::{Change, Store, StoreError};
use crate::todo::{Progress, TodoState};

pub use search::{HitField, SearchHit, title_match_positions};
pub use todos::{TodoFilter, TodoSort, TodoView, WorkState, work_state};

/// What the index knows about one item: the front matter without stages and resources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The item id.
    pub id: ItemId,
    /// Note or todo.
    pub kind: Kind,
    /// The title.
    pub title: String,
    /// The tags, sorted.
    pub tags: Vec<String>,
    /// The parent as stored, also when no such item exists.
    pub parent: Option<ItemId>,
    /// The position among the siblings.
    pub position: PosKey,
    /// Creation time.
    pub created: jiff::Timestamp,
    /// Time of the last change.
    pub updated: jiff::Timestamp,
    /// The todo fields; `None` for a note.
    pub todo: Option<TodoSummary>,
    /// The stage counts of this item alone; all zero for a note. See [`Index::rollup`].
    pub progress: Progress,
    /// The hash of the item file: the `expect` of the next change.
    pub hash: Hash,
}

/// The todo fields of an [`Entry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoSummary {
    /// Board ordering key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<PosKey>,
    /// Names of prerequisites of the current stage.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waits_for: Vec<String>,
    /// The derived state (§4.3), not the stored one.
    pub state: TodoState,
    /// The workflow slug.
    pub workflow: Option<String>,
    /// The due date.
    pub due: Option<jiff::civil::Date>,
    /// Open with a stage in progress.
    pub active: bool,
    /// Open with a blocked stage and none in progress.
    pub blocked: bool,
    /// The name of the next stage selected by [`crate::Todo::next_stage`].
    pub current_stage: Option<String>,
}

/// An item file that does not parse (D21). It is in no list of the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    /// The file.
    pub path: DocPath,
    /// Why it does not parse.
    pub error: FormatError,
}

/// Why an item reference (`REF` in §6) does not name one item.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RefError {
    /// Nothing matches.
    #[error("no item matches {0:?}")]
    NotFound(String),
    /// More than one item matches.
    #[error("{reference:?} matches {} items", .candidates.len())]
    Ambiguous {
        /// The reference as given.
        reference: String,
        /// The items that match, in id order.
        candidates: Vec<ItemId>,
    },
    /// An id prefix shorter than [`crate::limits::MIN_REF_PREFIX`].
    #[error("{0:?} is too short: an id prefix needs at least 6 characters")]
    TooShort(String),
}

/// The index of a store at one sequence number.
#[derive(Debug, Clone, Default)]
pub struct Index {
    entries: BTreeMap<ItemId, Entry>,
    bodies: HashMap<ItemId, String>,
    links: HashMap<ItemId, Vec<ItemId>>,
    backlinks: HashMap<ItemId, Vec<ItemId>>,
    unreadable: Vec<Unreadable>,
    tree: tree::Tree,
}

impl Index {
    /// Reads every item of the store. Never fails for a damaged item (D21).
    pub fn build(store: &Store) -> Result<Index, StoreError> {
        let mut index = Index::default();
        store.visit_items(|path, result| {
            let parsed = result
                .map_err(|e| FormatError::Field {
                    key: "document".into(),
                    reason: e.to_string(),
                })
                .and_then(|(bytes, hash)| {
                    let item = crate::Item::parse(&bytes)?;
                    if path.item_id() != Some(item.id) {
                        return Err(FormatError::Field {
                            key: "id".into(),
                            reason: "does not match file name".into(),
                        });
                    }
                    Ok((item, hash))
                });
            match parsed {
                Ok((item, hash)) => index.insert(item, hash),
                Err(error) => index.unreadable.push(Unreadable { path, error }),
            }
            Ok(())
        })?;
        Ok(index.finish())
    }

    /// Completes the tree and canonical ordering after all observations have been inserted.
    pub(crate) fn finish(mut self) -> Self {
        self.unreadable.sort_by(|a, b| a.path.cmp(&b.path));
        for sources in self.backlinks.values_mut() {
            sources.sort_unstable();
        }
        self.tree = tree::Tree::build(&self.entries);
        self
    }

    /// Inserts one distinct observation whose item id matches its file name.
    pub(crate) fn insert(&mut self, mut item: crate::Item, hash: Hash) {
        let id = item.id;
        let targets = links::extract(&item.body).items;
        for target in &targets {
            self.backlinks.entry(*target).or_default().push(id);
        }
        self.links.insert(id, targets);
        self.bodies.insert(id, item.body);
        let mut progress = Progress::default();
        let todo = item.todo.filter(|_| item.kind == Kind::Todo).map(|t| {
            progress = t.progress();
            let state = t.derived_state();
            let mut waits = Vec::new();
            let current = crate::graph::next_stage(&t.stages, Some(&mut waits));
            let waits_for = waits.into_iter().map(|stage| stage.name.clone()).collect();
            let current_stage = current.map(|stage| stage.name.clone());
            TodoSummary {
                rank: t.rank,
                waits_for,
                state,
                current_stage,
                active: state == TodoState::Open && progress.in_progress > 0,
                blocked: state == TodoState::Open
                    && progress.blocked > 0
                    && progress.in_progress == 0,
                workflow: t.workflow,
                due: t.due,
            }
        });
        item.tags.sort();
        self.entries.insert(
            id,
            Entry {
                id,
                hash,
                progress,
                todo,
                title: item.title,
                tags: item.tags,
                kind: item.kind,
                parent: item.parent,
                position: item.position,
                created: item.created,
                updated: item.updated,
            },
        );
    }

    /// Brings the index up to date with one change. May rebuild everything in v1.
    pub fn apply(&mut self, store: &Store, change: &Change) -> Result<(), StoreError> {
        if change.path.kind() == crate::DocKind::Item {
            *self = Self::build(store)?;
        }
        Ok(())
    }

    /// The entry of an item.
    pub fn get(&self, id: &ItemId) -> Option<&Entry> {
        self.entries.get(id)
    }

    /// Every entry, in id order (lost items included).
    pub fn entries(&self) -> Vec<&Entry> {
        self.entries.values().collect()
    }

    /// The root items, sorted by (`position`, `id`).
    pub fn roots(&self) -> &[ItemId] {
        &self.tree.roots
    }

    /// The children of an item, sorted by (`position`, `id`); empty for an unknown id.
    pub fn children(&self, id: &ItemId) -> &[ItemId] {
        self.tree.children.get(id).map_or(&[], Vec::as_slice)
    }

    /// The items with a missing parent or in a parent cycle, in id order (D21). They are in no
    /// other list; each is the root of its own subtree, except that the members of a cycle have
    /// no children among themselves.
    pub fn lost(&self) -> &[ItemId] {
        &self.tree.lost
    }

    /// The item files that do not parse.
    pub fn unreadable(&self) -> &[Unreadable] {
        &self.unreadable
    }

    /// The ancestors of an item, from the root down to its parent; empty for a root, a lost or
    /// an unknown item.
    pub fn ancestors(&self, id: &ItemId) -> Vec<ItemId> {
        let mut path = Vec::new();
        let mut node = id;
        while let Some(parent) = self.tree.parents.get(node) {
            path.push(*parent);
            node = parent;
        }
        path.reverse();
        path
    }

    /// The sum of [`Entry::progress`] over all non-cancelled todos in the subtree of `id`,
    /// itself included (§4.3).
    pub fn rollup(&self, id: &ItemId) -> Progress {
        self.tree.progress.get(id).copied().unwrap_or_default()
    }

    /// The todos that pass the filter, in the order of `filter.sort`.
    pub fn todos(&self, filter: &TodoFilter) -> Vec<ItemId> {
        todos::query(self, filter)
    }

    /// The items whose body links to `id`, in id order.
    pub fn backlinks(&self, id: &ItemId) -> &[ItemId] {
        self.backlinks.get(id).map_or(&[], Vec::as_slice)
    }

    /// The `noted:` links in the body of `id`, in the order of first appearance, also those to
    /// ids that no item has (broken links).
    pub fn links(&self, id: &ItemId) -> &[ItemId] {
        self.links.get(id).map_or(&[], Vec::as_slice)
    }

    /// Search: fuzzy on titles, then substring on tags and body; title hits first, best first.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        search::query(self, query, limit)
    }

    /// Resolves an item reference of §6: a full id, a unique id prefix of at least 6
    /// characters (any case), or `@words` when exactly one title contains every word (any
    /// case).
    pub fn resolve(&self, reference: &str) -> Result<ItemId, RefError> {
        let candidates: Vec<_> = if let Some(title) = reference.strip_prefix('@') {
            let folded = title.to_lowercase();
            let words: Vec<_> = folded.split_whitespace().collect();
            self.entries
                .values()
                .filter(|e| {
                    let title = e.title.to_lowercase();
                    !words.is_empty() && words.iter().all(|word| title.contains(word))
                })
                .map(|e| e.id)
                .collect()
        } else {
            if reference.len() < crate::limits::MIN_REF_PREFIX {
                return Err(RefError::TooShort(reference.into()));
            }
            let prefix = reference.to_ascii_uppercase();
            self.entries
                .keys()
                .copied()
                .filter(|id| id.to_string().starts_with(&prefix))
                .collect()
        };
        match candidates.as_slice() {
            [id] => Ok(*id),
            [] => Err(RefError::NotFound(reference.into())),
            _ => Err(RefError::Ambiguous {
                reference: reference.into(),
                candidates,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    #[test]
    fn collected_items_keep_the_observed_tree_hashes_and_states() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "projection").unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-damaged/items");
        let items = dir.path().join("items");
        for file in fs::read_dir(fixture).unwrap() {
            let file = file.unwrap();
            fs::copy(file.path(), items.join(file.file_name())).unwrap();
        }
        let original = Index::build(&store).unwrap();
        let mut observations = Vec::new();
        store
            .visit_items(|path, result| {
                let (bytes, hash) = result?;
                observations.push((path, bytes, hash));
                Ok(())
            })
            .unwrap();
        fs::rename(&items, dir.path().join("observed-items")).unwrap();

        let mut index = Index::default();
        for (path, bytes, hash) in observations {
            if let Ok(item) = crate::Item::parse(&bytes) {
                assert_eq!(path.item_id(), Some(item.id));
                index.insert(item, hash);
            }
        }
        let index = index.finish();
        assert_eq!(index.entries(), original.entries());
        assert_eq!(index.lost(), original.lost());
        assert_eq!(index.lost().len(), 4);
        let filter = TodoFilter {
            view: TodoView::All,
            sort: TodoSort::Tree,
            ..Default::default()
        };
        let order = index.todos(&filter);
        assert_eq!(order, original.todos(&filter));
        let cards: Vec<_> = order
            .iter()
            .map(|id| {
                let entry = index.get(id).unwrap();
                (entry.title.as_str(), work_state(entry).unwrap())
            })
            .collect();
        assert_eq!(
            cards,
            [
                ("Healthy todo", WorkState::NotStarted),
                ("Stale state: stored open, is done", WorkState::Done),
                ("Stale state: stored done, is open", WorkState::InProgress),
                ("Child of the orphan", WorkState::InProgress),
            ]
        );
    }
}
