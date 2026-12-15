//! The index: an in-memory view of all items for browsing, todo lists, links and search
//! (§5.4). It is built from a store and holds no reference to it.

// Stub of WP-00: WP-13 implements this directory and removes this attribute.
#![allow(unused_variables, dead_code)]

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

pub use search::{HitField, SearchHit};
pub use todos::{TodoFilter, TodoSort, TodoView};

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
    /// The name of the first stage that is neither done nor skipped.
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
    _private: (),
}

impl Index {
    /// Reads every item of the store. Never fails for a damaged item (D21).
    pub fn build(store: &Store) -> Result<Index, StoreError> {
        todo!()
    }

    /// Brings the index up to date with one change. May rebuild everything in v1.
    pub fn apply(&mut self, store: &Store, change: &Change) -> Result<(), StoreError> {
        todo!()
    }

    /// The entry of an item.
    pub fn get(&self, id: &ItemId) -> Option<&Entry> {
        todo!()
    }

    /// Every entry, in id order (lost items included).
    pub fn entries(&self) -> Vec<&Entry> {
        todo!()
    }

    /// The root items, sorted by (`position`, `id`).
    pub fn roots(&self) -> &[ItemId] {
        todo!()
    }

    /// The children of an item, sorted by (`position`, `id`); empty for an unknown id.
    pub fn children(&self, id: &ItemId) -> &[ItemId] {
        todo!()
    }

    /// The items with a missing parent or in a parent cycle, in id order (D21). They are in no
    /// other list; each is the root of its own subtree, except that the members of a cycle have
    /// no children among themselves.
    pub fn lost(&self) -> &[ItemId] {
        todo!()
    }

    /// The item files that do not parse.
    pub fn unreadable(&self) -> &[Unreadable] {
        todo!()
    }

    /// The ancestors of an item, from the root down to its parent; empty for a root, a lost or
    /// an unknown item.
    pub fn ancestors(&self, id: &ItemId) -> Vec<ItemId> {
        todo!()
    }

    /// The sum of [`Entry::progress`] over all non-cancelled todos in the subtree of `id`,
    /// itself included (§4.3).
    pub fn rollup(&self, id: &ItemId) -> Progress {
        todo!()
    }

    /// The todos that pass the filter, in the order of `filter.sort`.
    pub fn todos(&self, filter: &TodoFilter) -> Vec<ItemId> {
        todo!()
    }

    /// The items whose body links to `id`, in id order.
    pub fn backlinks(&self, id: &ItemId) -> &[ItemId] {
        todo!()
    }

    /// The `noted:` links in the body of `id`, in the order of first appearance, also those to
    /// ids that no item has (broken links).
    pub fn links(&self, id: &ItemId) -> &[ItemId] {
        todo!()
    }

    /// Search: fuzzy on titles, then substring on tags and body; title hits first, best first.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        todo!()
    }

    /// Resolves an item reference of §6: a full id, a unique id prefix of at least 6
    /// characters (any case), or `@words` when exactly one title contains every word (any
    /// case).
    pub fn resolve(&self, reference: &str) -> Result<ItemId, RefError> {
        todo!()
    }
}
