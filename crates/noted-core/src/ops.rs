//! Every mutation the front ends offer (D20, §5.4).
//!
//! Each op loads the doc, changes it, normalizes it, saves it with the caller's `expect` and
//! appends the matching event to the item's event log. `expect` is the hash the caller last
//! saw (`Entry::hash`); a doc that changed since gives `OpError::Store(StoreError::Stale)` and
//! changes nothing. The `Change` an op returns is the one of the item file.

// Stub of WP-00: WP-16 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::hash::Hash;
use crate::id::ItemId;
use crate::index::Index;
use crate::item::{FormatError, Item, Kind, Problem};
use crate::path::DocPath;
use crate::store::{Change, Expect, Store, StoreError};
use crate::todo::StageStatus;
use crate::workflow::Workflow;

/// Where an item goes in the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// First child of the given parent; `None` = first root item.
    First(Option<ItemId>),
    /// Last child of the given parent; `None` = last root item.
    Last(Option<ItemId>),
    /// Sibling directly before the given item.
    Before(ItemId),
    /// Sibling directly after the given item.
    After(ItemId),
}

impl Default for Placement {
    /// Last root item.
    fn default() -> Placement {
        Placement::Last(None)
    }
}

/// What `create_item` needs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewItem {
    /// Note or todo.
    pub kind: Kind,
    /// The title.
    pub title: String,
    /// Where it goes. Default: last root item.
    pub place: Placement,
    /// The tags.
    pub tags: Vec<String>,
    /// The Markdown body.
    pub body: String,
    /// For a todo: the slug of the workflow whose stages are copied; `None` = the store's
    /// `todo.default_workflow`. Ignored for a note.
    pub workflow: Option<String>,
    /// For a todo: the due date. Ignored for a note.
    pub due: Option<jiff::civil::Date>,
}

/// The fields `update_item` changes; `None` leaves a field as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemPatch {
    /// A new title.
    pub title: Option<String>,
    /// A new set of tags.
    pub tags: Option<Vec<String>>,
    /// A new body.
    pub body: Option<String>,
    /// A new due date; `Some(None)` removes it. Refused for a note.
    pub due: Option<Option<jiff::civil::Date>>,
}

/// What `delete_item` does with the children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteMode {
    /// Delete the descendants too.
    Subtree,
    /// Move the children to the deleted item's parent, in its place, then delete it.
    Reparent,
}

/// One change to the stage list of a todo. Stages are named by their id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StagesEdit {
    /// Add a stage (not started) after the stage `after`; `None` = at the end.
    Add {
        /// The name of the new stage.
        name: String,
        /// The id of the stage it follows.
        after: Option<String>,
    },
    /// Give a stage a new name.
    Rename {
        /// The stage id.
        stage: String,
        /// The new name.
        name: String,
    },
    /// Set or remove the note of a stage.
    SetNote {
        /// The stage id.
        stage: String,
        /// The new note; `None` removes it.
        note: Option<String>,
    },
    /// Move a stage to the 0-based place `to` of the list (counted after its removal).
    Move {
        /// The stage id.
        stage: String,
        /// The new place; a value past the end means the end.
        to: usize,
    },
    /// Remove a stage. Refused for the only stage (D6).
    Remove {
        /// The stage id.
        stage: String,
    },
}

/// What `add_resource` needs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewResource {
    /// Absolute `http` or `https` URL.
    pub url: String,
    /// Optional title.
    pub title: Option<String>,
    /// Optional one-line note.
    pub note: Option<String>,
}

/// Why an op failed. Nothing was changed.
#[derive(Debug, thiserror::Error)]
pub enum OpError {
    /// The store refused; a stale `expect` is `StoreError::Stale`.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// No such item.
    #[error("item {0} not found")]
    NotFound(ItemId),
    /// The stored item does not parse, so it cannot be changed; edit the file.
    #[error("{path} cannot be read: {error}")]
    Unreadable {
        /// The item file.
        path: DocPath,
        /// Why it does not parse.
        error: FormatError,
    },
    /// A todo op on a note.
    #[error("item {0} is not a todo")]
    NotATodo(ItemId),
    /// No stage with this id in the item.
    #[error("item {item} has no stage {stage:?}")]
    UnknownStage {
        /// The item.
        item: ItemId,
        /// The stage id as given.
        stage: String,
    },
    /// No resource with this id in the item.
    #[error("item {item} has no resource {resource:?}")]
    UnknownResource {
        /// The item.
        item: ItemId,
        /// The resource id as given.
        resource: String,
    },
    /// No workflow with this slug in the store.
    #[error("workflow {0:?} not found")]
    UnknownWorkflow(String),
    /// The result would break a rule of §4.2 or §4.4; the problems name the keys.
    #[error("{}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    Invalid(Vec<Problem>),
    /// A move that would put an item under itself or a descendant.
    #[error("cannot move item {item} under itself or one of its descendants")]
    Cycle {
        /// The item to move.
        item: ItemId,
    },
    /// Removing the only stage of a todo (D6).
    #[error("a todo needs at least one stage")]
    LastStage,
}

impl OpError {
    /// Whether the op failed because the doc changed since the caller read it.
    pub fn is_stale(&self) -> bool {
        matches!(self, OpError::Store(StoreError::Stale { .. }))
    }
}

/// Reads an item and its hash; the hash is the `expect` of a following op.
pub fn load_item(store: &Store, id: &ItemId) -> Result<(Item, Hash), OpError> {
    checked_item(store, id, Expect::Any)
}

fn invalid(key: &str, message: impl ToString) -> OpError {
    OpError::Invalid(vec![Problem { key: key.into(), message: message.to_string() }])
}

fn check(path: &DocPath, current: Option<Hash>, expect: Expect) -> Result<(), OpError> {
    if expect == Expect::Any || expect == current.map_or(Expect::Absent, Expect::Hash) { return Ok(()); }
    Err(StoreError::Stale { path: path.clone(), current }.into())
}

fn checked_item(store: &Store, id: &ItemId, expect: Expect) -> Result<(Item, Hash), OpError> {
    let path = DocPath::item(id);
    let doc = store.read(&path)?;
    check(&path, doc.as_ref().map(|d| d.1), expect)?;
    let (bytes, hash) = doc.ok_or(OpError::NotFound(*id))?;
    let item = Item::parse(&bytes).map_err(|error| OpError::Unreadable { path, error })?;
    if item.id != *id { return Err(invalid("id", "does not match filename")); }
    Ok((item, hash))
}

/// Creates an item with a fresh id. The index is used to find the position key.
pub fn create_item(
    store: &Store,
    index: &Index,
    new: NewItem,
    actor: &str,
) -> Result<(ItemId, Change), OpError> {
    todo!()
}

/// Changes title, tags, body or due date.
pub fn update_item(
    store: &Store,
    id: &ItemId,
    patch: ItemPatch,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}

/// Moves an item to a new parent or a new place among its siblings. Refuses to put an item
/// under itself or a descendant.
pub fn move_item(
    store: &Store,
    index: &Index,
    id: &ItemId,
    to: Placement,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}

/// Deletes an item and its event log, and its descendants or not as `mode` says. Returns the
/// changes of all item files it touched.
pub fn delete_item(
    store: &Store,
    index: &Index,
    id: &ItemId,
    mode: DeleteMode,
    actor: &str,
) -> Result<Vec<Change>, OpError> {
    todo!()
}

/// Sets the status of the stage with the id `stage`.
pub fn set_stage(
    store: &Store,
    id: &ItemId,
    stage: &str,
    status: StageStatus,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}

/// Adds, renames, annotates, moves or removes a stage.
pub fn edit_stages(
    store: &Store,
    id: &ItemId,
    edit: StagesEdit,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}

/// Cancels a todo (`true`) or reopens it (`false`; the state is then derived again).
pub fn set_cancelled(
    store: &Store,
    id: &ItemId,
    cancelled: bool,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}

/// Adds a resource to an item and returns its new id.
pub fn add_resource(
    store: &Store,
    id: &ItemId,
    new: NewResource,
    expect: Expect,
    actor: &str,
) -> Result<(String, Change), OpError> {
    todo!()
}

/// Removes the resource with the id `resource`. The archived blob, if any, stays in the store.
pub fn remove_resource(
    store: &Store,
    id: &ItemId,
    resource: &str,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}

/// Records that `blob` is the archived copy of the resource: sets `archive` and
/// `archived_at`, sets the resource's title to `title` when it has none, and appends an
/// `archived` event.
pub fn set_archive(
    store: &Store,
    id: &ItemId,
    resource: &str,
    blob: &Hash,
    title: Option<&str>,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}

/// Reads a workflow and its hash; `None` when the store has no workflow with this slug.
pub fn load_workflow(store: &Store, slug: &str) -> Result<Option<(Workflow, Hash)>, OpError> {
    let path = DocPath::workflow(slug).map_err(|e| invalid("slug", e))?;
    store.read(&path)?.map(|(bytes, hash)| Workflow::parse(&bytes).map(|w| (w,hash)).map_err(|error| OpError::Unreadable { path, error })).transpose()
}

/// Every workflow of the store with its slug, in slug order. Files that do not parse are
/// left out.
pub fn list_workflows(store: &Store) -> Result<Vec<(String, Workflow)>, OpError> {
    let mut result = Vec::new();
    for (path, _) in store.list()? {
        if let Some(slug) = path.workflow_slug() {
            match load_workflow(store,slug) {
                Ok(Some((workflow,_))) => result.push((slug.to_owned(),workflow)),
                Ok(None) | Err(OpError::Unreadable { .. }) => (),
                Err(err) => return Err(err),
            }
        }
    }
    result.sort_by(|a,b| a.0.cmp(&b.0));
    Ok(result)
}

/// Creates or replaces `workflows/<slug>.toml`. Existing todos are not changed (D8).
pub fn save_workflow(
    store: &Store,
    slug: &str,
    workflow: &Workflow,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    let path = DocPath::workflow(slug).map_err(|e| invalid("slug", e))?;
    let current = store.read(&path)?.map(|d| d.1);
    check(&path,current,expect)?;
    let bytes = workflow.to_bytes();
    Workflow::parse(&bytes).map_err(|e| invalid("workflow", e))?;
    Ok(store.write(&path,&bytes,current.map_or(Expect::Absent,Expect::Hash),actor)?)
}
