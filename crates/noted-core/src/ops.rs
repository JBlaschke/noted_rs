//! Every mutation the front ends offer (D20, §5.4).
//!
//! Each op loads the doc, changes it, normalizes it, saves it with the caller's `expect` and
//! appends the matching event to the item's event log. `expect` is the hash the caller last
//! saw (`Entry::hash`); a doc that changed since gives `OpError::Store(StoreError::Stale)` and
//! changes nothing. The `Change` an op returns is the one of the item file.

mod board;
mod files;
mod labels;
mod schema;
mod stages;
mod workflow;

pub use board::{board_init, move_card, set_columns};
pub use files::{StoredFile, attach_file, clean_file_name, import_file, media_type_for, seal_file};
pub use labels::{define_label, delete_label, rename_label, set_labels};
pub use schema::{load_config, raise_schema};
pub use stages::{StageDraft, edit_stages, replace_stages, set_resource_note};
pub use workflow::edit_workflow;

use crate::position::PosKey;
use std::collections::{BTreeMap, BTreeSet};

use crate::events::{Event, EventKind};
use crate::hash::Hash;
use crate::id::ItemId;
use crate::index::Index;
use crate::item::Resource;
use crate::item::{FormatError, Item, Kind, Problem, ResourceKind};
use crate::limits::MAX_DOC_BYTES;
use crate::path::DocPath;
use crate::repository::{RepoInput, check_address, check_pin, check_ref};
use crate::store::{BatchAction, BatchDoc, Change, Expect, Store, StoreError};
use crate::todo::{Stage, StageStatus, Todo, TodoState};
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
    /// For a todo: start with no workflow and the one stage "Done" (D47, Q42): the todo has no
    /// `workflow` key, and neither `todo.default_workflow` nor a workflow file is read. Refused
    /// together with `workflow: Some(_)`. Ignored for a note.
    pub own_stages: bool,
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
    /// Replace the prerequisites of one stage.
    SetNeeds { stage: String, needs: Vec<String> },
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

/// Why an op failed. Invalid and stale operations leave documents unchanged.
/// After an uncertain storage I/O error, re-read the documents before retrying:
/// the store may already have committed the operation and its events.
#[derive(Debug, thiserror::Error)]
pub enum OpError {
    #[error("stage {stage} waits for {}", .waits_for.join(" and "))]
    Waiting {
        stage: String,
        waits_for: Vec<String>,
    },
    #[error("stage cycle: {}", .stages.join(" -> "))]
    StageCycle { stages: Vec<String> },
    #[error("unknown label {0}")]
    UnknownLabel(String),
    #[error("label {0} already exists")]
    LabelExists(String),
    #[error("{0} is not a column")]
    NotAColumn(String),
    #[error("{}", no_rank_message(.before.as_ref(), .after.as_ref()))]
    NoRank {
        before: Option<ItemId>,
        after: Option<ItemId>,
    },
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

fn no_rank_message(before: Option<&ItemId>, after: Option<&ItemId>) -> String {
    match (before, after) {
        (Some(b), Some(a)) => format!("no place between {b} and {a}; move {a} further down first"),
        (None, Some(a)) => format!("no place above {a}; move {a} further down first"),
        (Some(b), None) => format!("no place below {b}; move {b} further up first"),
        (None, None) => "no place for the card".to_owned(),
    }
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
    OpError::Invalid(vec![Problem {
        key: key.into(),
        message: message.to_string(),
    }])
}

fn check(path: &DocPath, current: Option<Hash>, expect: Expect) -> Result<(), OpError> {
    if expect == Expect::Any || expect == current.map_or(Expect::Absent, Expect::Hash) {
        return Ok(());
    }
    Err(StoreError::Stale {
        path: path.clone(),
        current,
    }
    .into())
}

fn checked_doc(
    store: &Store,
    path: &DocPath,
    expect: Expect,
) -> Result<Option<(Vec<u8>, Hash)>, OpError> {
    let doc = match store.read(path) {
        Err(error @ StoreError::TooLarge { .. }) if expect != Expect::Any => {
            check(path, store.live_hash(path)?, expect)?;
            return Err(error.into());
        }
        result => result?,
    };
    check(path, doc.as_ref().map(|d| d.1), expect)?;
    Ok(doc)
}

fn checked_item(store: &Store, id: &ItemId, expect: Expect) -> Result<(Item, Hash), OpError> {
    let path = DocPath::item(id);
    let doc = checked_doc(store, &path, expect)?;
    let (bytes, hash) = doc.ok_or(OpError::NotFound(*id))?;
    let item = Item::parse(&bytes).map_err(|error| OpError::Unreadable { path, error })?;
    if item.id != *id {
        return Err(invalid("id", "does not match filename"));
    }
    Ok((item, hash))
}

fn write_doc(path: DocPath, expected: Option<Hash>, bytes: Vec<u8>) -> Result<BatchDoc, OpError> {
    if bytes.len() as u64 > MAX_DOC_BYTES {
        return Err(StoreError::TooLarge {
            limit: MAX_DOC_BYTES,
        }
        .into());
    }
    Ok(BatchDoc {
        path,
        expected,
        action: BatchAction::Write(bytes),
    })
}

fn prepare(
    store: &Store,
    item: &mut Item,
    old: Option<(&Item, Hash)>,
    kinds: Vec<EventKind>,
    actor: &str,
    window: Option<&PositionWindow>,
) -> Result<Vec<BatchDoc>, OpError> {
    prepare_with_reader(
        &mut store.doc_reader(false),
        item,
        old,
        kinds,
        actor,
        window,
    )
}

fn prepare_with_reader(
    read: &mut impl FnMut(&DocPath) -> crate::store::DocRead,
    item: &mut Item,
    old: Option<(&Item, Hash)>,
    mut kinds: Vec<EventKind>,
    actor: &str,
    window: Option<&PositionWindow>,
) -> Result<Vec<BatchDoc>, OpError> {
    item.normalize();
    validate_item(item)?;
    let expected = old.map(|(_, hash)| hash);
    let original = old.map(|(item, _)| item);
    if let Some(todo) = &mut item.todo {
        let previous = original.and_then(|i| i.todo.as_ref());
        if let Some(previous) = previous {
            clear_removed_stage_needs(previous, todo);
        }
        check_stages(previous, todo)?;
    }
    if let Some(original) = original
        && original.tags != item.tags
    {
        let before: BTreeSet<_> = original
            .tags
            .iter()
            .filter(|s| crate::item::is_tag(s))
            .cloned()
            .collect();
        let after: BTreeSet<_> = item.tags.iter().cloned().collect();
        if before != after {
            kinds.push(EventKind::Labels {
                added: after.difference(&before).cloned().collect(),
                removed: before.difference(&after).cloned().collect(),
            });
        }
    }
    let mut bytes = item.to_bytes();
    if bytes.len() as u64 > MAX_DOC_BYTES
        && let Some(window) = window
    {
        // Position keys are ASCII alphanumerics in an unescaped TOML string. Replacing
        // the key changes the normalized document length by exactly the key-length delta.
        let budget = key_budget(item, bytes.len());
        item.position = window
            .least_key(item.id, budget)
            .ok_or(StoreError::TooLarge {
                limit: MAX_DOC_BYTES,
            })?;
        bytes = item.to_bytes();
    }
    let mut writes = vec![write_doc(DocPath::item(&item.id), expected, bytes)?];
    if !kinds.is_empty() {
        let path = DocPath::events(&item.id);
        let (mut bytes, expect) = read(&path)?.map_or((Vec::new(), None), |(b, h)| (b, Some(h)));
        if !bytes.is_empty() && bytes.last() != Some(&b'\n') {
            bytes.push(b'\n');
        }
        for kind in kinds {
            let mut event = Event::new(kind, actor);
            event.at = item.updated;
            let line = event.to_line();
            if line.len() as u64 + bytes.len() as u64 > MAX_DOC_BYTES {
                return Err(StoreError::TooLarge {
                    limit: MAX_DOC_BYTES,
                }
                .into());
            }
            bytes.extend_from_slice(line.as_bytes());
        }
        writes.push(write_doc(path, expect, bytes)?);
    }
    Ok(writes)
}

// Match retained stages by the first old row with their id, as check_change does.
fn first_stages_by_id(todo: &Todo) -> BTreeMap<&str, &Stage> {
    let mut stages = BTreeMap::new();
    for stage in &todo.stages {
        stages.entry(stage.id.as_str()).or_insert(stage);
    }
    stages
}

fn clear_removed_stage_needs(old: &Todo, new: &mut Todo) {
    fn id(stage: &Stage) -> &str {
        &stage.id
    }
    if old.stages.iter().map(id).eq(new.stages.iter().map(id)) {
        return;
    }
    let mut removed: BTreeSet<_> = old.stages.iter().map(id).collect();
    for stage in &new.stages {
        removed.remove(stage.id.as_str());
    }
    if removed.is_empty() {
        return;
    }

    let previous = first_stages_by_id(old);
    for stage in &mut new.stages {
        if let Some(before) = previous.get(stage.id.as_str()) {
            let inherited: BTreeSet<_> = before
                .needs
                .iter()
                .filter(|id| removed.contains(id.as_str()))
                .collect();
            // Leave a newly added reference to a missing stage for the transition check.
            stage.needs.retain(|id| !inherited.contains(id));
        }
    }
}

fn check_stages(old: Option<&Todo>, new: &Todo) -> Result<(), OpError> {
    use crate::graph::Refusal;
    let name = |id: String| {
        new.stages
            .iter()
            .find(|s| s.id == id)
            .map_or(id, |s| s.name.clone())
    };
    crate::graph::check_change(old, new).map_err(|error| match error {
        Refusal::Waiting { stage, waits_for } => OpError::Waiting {
            stage: name(stage),
            waits_for: waits_for.into_iter().map(name).collect(),
        },
        Refusal::Cycle { stages } => OpError::StageCycle {
            stages: stages.into_iter().map(name).collect(),
        },
        Refusal::UnknownNeed { stage, need } => invalid(
            &format!("todo.stages[{stage}].needs"),
            format!("invalid prerequisite {need}"),
        ),
        Refusal::TooManyNeeds { stage } => invalid(
            &format!("todo.stages[{stage}].needs"),
            format!(
                "at most {} distinct prerequisites are allowed",
                crate::limits::MAX_STAGE_NEEDS
            ),
        ),
    })
}

fn apply(store: &Store, docs: Vec<BatchDoc>, actor: &str) -> Result<Vec<Change>, OpError> {
    commit(store, None, docs, None, actor)?.ok_or_else(|| {
        StoreError::Io(std::io::Error::other(
            "unfenced batch unexpectedly invalidated",
        ))
        .into()
    })
}

fn commit(
    store: &Store,
    head: Option<u64>,
    mut docs: Vec<BatchDoc>,
    observed_config: Option<&[u8]>,
    actor: &str,
) -> Result<Option<Vec<Change>>, OpError> {
    let refusal = match schema::raise(store, &mut docs, observed_config) {
        Ok(()) => None,
        Err(error @ OpError::Invalid(_)) => {
            // Refuse only if this plan still describes the store. Keep every original
            // precondition, including the marker that a first raise added to the batch.
            for doc in &mut docs {
                doc.action = BatchAction::Check;
            }
            Some(error)
        }
        Err(error) => return Err(error),
    };
    #[cfg(test)]
    tests::run_before_commit();
    let changes = store.apply_batch(head, &docs, actor)?;
    if let Some(error) = refusal
        && changes.is_some()
    {
        return Err(error);
    }
    Ok(changes)
}

fn save(
    store: &Store,
    item: &mut Item,
    old: (&Item, Hash),
    kinds: Vec<EventKind>,
    actor: &str,
) -> Result<Change, OpError> {
    let writes = prepare(store, item, Some(old), kinds, actor, None)?;
    apply(store, writes, actor)?
        .into_iter()
        .next()
        .ok_or(OpError::NotFound(item.id))
}

fn change(
    store: &Store,
    id: &ItemId,
    expect: Expect,
    actor: &str,
    edit: impl FnOnce(&mut Item) -> Result<Option<EventKind>, OpError>,
) -> Result<Change, OpError> {
    let (mut item, hash) = checked_item(store, id, expect)?;
    let original = item.clone();
    let before = item.todo.as_ref().map(|t| (t.state, t.derived_state()));
    item.updated = change_time();
    let mut kinds: Vec<_> = edit(&mut item)?.into_iter().collect();
    kinds.extend(state_event(before, &item));
    save(store, &mut item, (&original, hash), kinds, actor)
}

fn change_time() -> jiff::Timestamp {
    #[cfg(test)]
    if let Some(at) = tests::NEXT_CHANGE_TIME.take() {
        return at;
    }
    jiff::Timestamp::now()
}

fn state_event(before: Option<(TodoState, TodoState)>, item: &Item) -> Option<EventKind> {
    if let (Some((stored, derived)), Some(to)) =
        (before, item.todo.as_ref().map(Todo::derived_state))
        && (stored != to || derived != to)
    {
        let from = if derived != to { derived } else { stored };
        return Some(EventKind::State { from, to });
    }
    None
}

fn validate_item(item: &Item) -> Result<(), OpError> {
    let problems = item.validate();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(OpError::Invalid(problems))
    }
}

fn stage_event(stage: &str, from: StageStatus, to: StageStatus) -> Option<EventKind> {
    (from != to).then(|| EventKind::Stage {
        stage: stage.into(),
        from,
        to,
    })
}

fn todo(item: &mut Item) -> Result<&mut Todo, OpError> {
    if item.kind != Kind::Todo {
        return Err(OpError::NotATodo(item.id));
    }
    item.todo
        .as_mut()
        .ok_or_else(|| invalid("todo", "missing todo table"))
}

fn stage_index(id: ItemId, todo: &Todo, stage: &str) -> Result<usize, OpError> {
    todo.stages
        .iter()
        .position(|s| s.id == stage)
        .ok_or_else(|| OpError::UnknownStage {
            item: id,
            stage: stage.into(),
        })
}

fn fresh_id(item: &Item) -> String {
    loop {
        let id = crate::id::short_id();
        if item.resource(&id).is_none() && item.todo.as_ref().is_none_or(|t| t.stage(&id).is_none())
        {
            return id;
        }
    }
}

type Slot = (PosKey, ItemId);

fn key_budget(item: &Item, normalized_bytes: usize) -> usize {
    (MAX_DOC_BYTES as usize).saturating_sub(normalized_bytes - item.position.as_str().len())
}

#[derive(Clone)]
struct PositionWindow {
    left: Option<Slot>,
    right: Option<Slot>,
}

impl PositionWindow {
    fn least_key(&self, id: ItemId, budget: usize) -> Option<PosKey> {
        if budget == 0 {
            return None;
        }
        let fits = |key: &PosKey| {
            let slot = (key, id);
            key.as_str().len() <= budget
                && self.left.as_ref().is_none_or(|(k, i)| (k, *i) < slot)
                && self.right.as_ref().is_none_or(|(k, i)| slot < (k, *i))
        };
        if let Some((key, _)) = &self.left
            && fits(key)
        {
            return Some(key.clone());
        }
        // Find the least key strictly above the lower boundary within the budget. If
        // even this key exceeds the upper boundary, no bounded interior key can fit.
        let lower = self.left.as_ref().map_or("", |(k, _)| k.as_str());
        let text = if lower.len() < budget {
            format!("{lower}0")
        } else {
            let prefix = &lower[..budget];
            let i = prefix.bytes().rposition(|b| b < b'z')?;
            let next = (prefix.as_bytes()[i] + 1..=b'z').find(u8::is_ascii_alphanumeric)?;
            format!("{}{}", &prefix[..i], char::from(next))
        };
        text.parse::<PosKey>().ok().filter(fits)
    }
}

fn gap(id: ItemId, left: Option<&Slot>, right: Option<&Slot>) -> Result<PosKey, OpError> {
    let a = left.map(|s| &s.0);
    let b = right.map(|s| &s.0);
    let mut middle = PosKey::between(a, b);
    // Leave room for subsequent children of a reparent: A..B00 can give B, but
    // B..B00 has only one interior key, while A..B still has unbounded space.
    if b.and_then(|k| k.as_str().strip_prefix(middle.as_str()))
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b == b'0'))
    {
        let lower = PosKey::between(a, Some(&middle));
        if lower < middle {
            middle = lower;
        }
    }
    // The fractional allocator avoids trailing zeroes. Hand-written keys can leave
    // a finite interval (e.g. A to A00), whose only interior keys end in zeroes.
    let successor = format!("{}0", a.map_or("", PosKey::as_str))
        .parse::<PosKey>()
        .ok();
    for key in [Some(middle), a.cloned(), successor, b.cloned()]
        .into_iter()
        .flatten()
    {
        let candidate = (key.clone(), id);
        if left.is_none_or(|l| l < &candidate) && right.is_none_or(|r| &candidate < r) {
            return Ok(key);
        }
    }
    Err(invalid("position", "no key fits between these siblings"))
}

fn siblings(index: &Index, parent: Option<ItemId>, exclude: ItemId) -> Vec<Slot> {
    let mut slots: Vec<_> = index
        .entries()
        .into_iter()
        .filter(|e| e.parent == parent && e.id != exclude)
        .map(|e| (e.position.clone(), e.id))
        .collect();
    slots.sort();
    slots
}

fn placement(
    index: &Index,
    id: ItemId,
    to: Placement,
) -> Result<(Option<ItemId>, PositionWindow), OpError> {
    let parent = match to {
        Placement::First(p) | Placement::Last(p) => p,
        Placement::Before(peer) | Placement::After(peer) => {
            index.get(&peer).ok_or(OpError::NotFound(peer))?.parent
        }
    };
    check_parent(index, id, parent)?;
    let slots = siblings(index, parent, id);
    let i = match to {
        Placement::First(_) => 0,
        Placement::Last(_) => slots.len(),
        Placement::Before(peer) | Placement::After(peer) => {
            slots
                .iter()
                .position(|s| s.1 == peer)
                .ok_or_else(|| invalid("position", "cannot place an item beside itself"))?
                + usize::from(matches!(to, Placement::After(_)))
        }
    };
    let (left, right) = slots.split_at(i);
    Ok((
        parent,
        PositionWindow {
            left: left.last().cloned(),
            right: right.first().cloned(),
        },
    ))
}

fn check_parent(index: &Index, id: ItemId, parent: Option<ItemId>) -> Result<(), OpError> {
    let mut seen = BTreeSet::new();
    let mut ancestor = parent;
    while let Some(a) = ancestor {
        if a == id || !seen.insert(a) {
            return Err(OpError::Cycle { item: id });
        }
        ancestor = index.get(&a).ok_or(OpError::NotFound(a))?.parent;
    }
    Ok(())
}

fn current_placement(
    store: &Store,
    live: &Index,
    index: &Index,
    id: ItemId,
    to: Placement,
) -> Result<(Option<ItemId>, PositionWindow), OpError> {
    if let Placement::Before(peer) | Placement::After(peer) = to {
        let previous = index.get(&peer).ok_or(OpError::NotFound(peer))?;
        let current = live.get(&peer);
        if current.is_none_or(|e| e.parent != previous.parent) {
            let path = DocPath::item(&peer);
            let current = match current {
                Some(e) => Some(e.hash),
                None => store.read(&path)?.map(|d| d.1),
            };
            return Err(StoreError::Stale { path, current }.into());
        }
    }
    placement(live, id, to)
}

fn dependency(path: DocPath, hash: Hash) -> BatchDoc {
    BatchDoc {
        path,
        expected: Some(hash),
        action: BatchAction::Check,
    }
}

// The head detects cooperating writers that add a child outside the known set. Hash
// checks also cover raw edits to the ancestors and siblings actually used for placement.
fn tree_dependencies(
    index: &Index,
    id: ItemId,
    parent: Option<ItemId>,
    siblings: bool,
) -> Vec<BatchDoc> {
    let mut ids = BTreeSet::new();
    if let Some(p) = parent {
        ids.insert(p);
        ids.extend(index.ancestors(&p));
    }
    if siblings {
        ids.extend(
            index
                .entries()
                .into_iter()
                .filter(|e| e.parent == parent && e.id != id)
                .map(|e| e.id),
        );
    }
    ids.into_iter()
        .filter_map(|key| index.get(&key))
        .map(|e| dependency(DocPath::item(&e.id), e.hash))
        .collect()
}

fn tree_commit(
    store: &Store,
    actor: &str,
    mut plan: impl FnMut(&Index, &mut Option<Vec<u8>>) -> Result<Vec<BatchDoc>, OpError>,
) -> Result<Vec<Change>, OpError> {
    loop {
        let head = store.plan_head()?;
        let live = Index::build(store)?;
        let mut config = None;
        let docs = plan(&live, &mut config)?;
        if let Some(changes) = commit(store, Some(head), docs, config.as_deref(), actor)? {
            return Ok(changes
                .into_iter()
                .filter(|c| c.path.kind() == crate::path::DocKind::Item)
                .collect());
        }
    }
}

/// Creates an item with a fresh id. The index is used to find the position key.
pub fn create_item(
    store: &Store,
    index: &Index,
    new: NewItem,
    actor: &str,
) -> Result<(ItemId, Change), OpError> {
    let id = ItemId::generate();
    if new.kind == Kind::Todo && new.own_stages && new.workflow.is_some() {
        return Err(invalid(
            "workflow",
            "a todo with its own stages has no workflow",
        ));
    }
    let mut changes = tree_commit(store, actor, |live, observed| {
        let (parent, window) = current_placement(store, live, index, id, new.place)?;
        let position = gap(id, window.left.as_ref(), window.right.as_ref())?;
        let mut docs = tree_dependencies(live, id, parent, true);
        let todo = if new.kind == Kind::Todo && new.own_stages {
            let mut t = Todo::new(None, Workflow::simple().instantiate());
            t.due = new.due;
            Some(t)
        } else if new.kind == Kind::Todo {
            let slug = match &new.workflow {
                Some(slug) => slug.clone(),
                None => {
                    let path = DocPath::config();
                    let (bytes, hash) = store
                        .read(&path)?
                        .ok_or_else(|| StoreError::NotAStore(store.dir().into()))?;
                    let config = crate::config::StoreConfig::parse(&bytes).map_err(|error| {
                        OpError::Unreadable {
                            path: path.clone(),
                            error,
                        }
                    })?;
                    docs.push(dependency(path, hash));
                    *observed = Some(bytes);
                    config.todo.default_workflow
                }
            };
            let (workflow, hash) = load_workflow(store, &slug)?
                .ok_or_else(|| OpError::UnknownWorkflow(slug.clone()))?;
            docs.push(dependency(
                DocPath::workflow(&slug).map_err(|e| invalid("slug", e))?,
                hash,
            ));
            let mut t = Todo::new(Some(slug), workflow.instantiate());
            t.due = new.due;
            Some(t)
        } else {
            None
        };
        let now = jiff::Timestamp::now();
        let mut item = Item {
            id,
            kind: new.kind,
            title: new.title.clone(),
            parent,
            position,
            tags: new.tags.clone(),
            body: new.body.clone(),
            todo,
            created: now,
            updated: now,
            resources: Vec::new(),
            extra: Default::default(),
        };
        docs.extend(prepare(
            store,
            &mut item,
            None,
            vec![EventKind::Created],
            actor,
            Some(&window),
        )?);
        Ok(docs)
    })?;
    let change = changes.pop().ok_or(OpError::NotFound(id))?;
    Ok((id, change))
}

/// Changes title, tags, body or due date.
pub fn update_item(
    store: &Store,
    id: &ItemId,
    patch: ItemPatch,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    change(store, id, expect, actor, |item| {
        if let Some(due) = patch.due {
            todo(item)?.due = due;
        }
        if let Some(title) = patch.title {
            item.title = title;
        }
        if let Some(tags) = patch.tags {
            item.tags = tags;
        }
        if let Some(body) = patch.body {
            item.body = body;
        }
        Ok(None)
    })
}

/// Saves a full draft against its original hash, returning `None` for an identical valid draft.
pub fn save_edited_item(
    store: &Store,
    id: &ItemId,
    bytes: &[u8],
    expected: Hash,
    actor: &str,
) -> Result<Option<Change>, OpError> {
    let (original, _) = checked_item(store, id, Expect::Hash(expected))?;
    if bytes.len() as u64 > MAX_DOC_BYTES {
        return Err(StoreError::TooLarge {
            limit: MAX_DOC_BYTES,
        }
        .into());
    }
    if Hash::of(bytes) == expected {
        validate_item(&original)?;
        apply(store, vec![dependency(DocPath::item(id), expected)], actor)?;
        return Ok(None);
    }
    let mut edited = Item::parse(bytes).map_err(|e| invalid("document", e))?;
    if edited.id != *id {
        return Err(invalid("id", "does not match filename"));
    }
    let events = editor_events(&original, &edited);
    edited.updated = jiff::Timestamp::now();
    if edited.parent != original.parent {
        let mut changes = tree_commit(store, actor, |live, _| {
            check_parent(live, *id, edited.parent)?;
            let mut docs = tree_dependencies(live, *id, edited.parent, false);
            docs.extend(prepare(
                store,
                &mut edited,
                Some((&original, expected)),
                events.clone(),
                actor,
                None,
            )?);
            Ok(docs)
        })?;
        return changes.pop().map(Some).ok_or(OpError::NotFound(*id));
    }
    save(store, &mut edited, (&original, expected), events, actor).map(Some)
}

fn editor_events(original: &Item, edited: &Item) -> Vec<EventKind> {
    let mut kinds = Vec::new();
    if let (Some(old), Some(new)) = (&original.todo, &edited.todo) {
        let previous = first_stages_by_id(old);
        for s in &new.stages {
            if let Some(before) = previous.get(s.id.as_str()) {
                kinds.extend(stage_event(&s.id, before.status, s.status));
            }
        }
        kinds.extend(state_event(Some((old.state, old.derived_state())), edited));
    }
    if original.parent != edited.parent {
        kinds.push(EventKind::Moved {
            parent: edited.parent,
        });
    }
    let archives: BTreeMap<_, _> = original
        .resources
        .iter()
        .filter_map(|r| Some((r.id.as_str(), r.archive?)))
        .collect();
    for r in &edited.resources {
        if r.archive.is_some() && r.archive.as_ref() != archives.get(r.id.as_str()) {
            kinds.push(EventKind::Archived {
                resource: r.id.clone(),
            });
        }
    }
    kinds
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
    let (original, hash) = checked_item(store, id, expect)?;
    let mut changes = tree_commit(store, actor, |live, _| {
        let mut item = original.clone();
        let (parent, window) = current_placement(store, live, index, *id, to)?;
        let position = gap(*id, window.left.as_ref(), window.right.as_ref())?;
        let mut docs = tree_dependencies(live, *id, parent, true);
        let moved = item.parent != parent;
        item.parent = parent;
        item.position = position;
        item.updated = jiff::Timestamp::now();
        let mut kinds: Vec<_> = moved
            .then_some(EventKind::Moved { parent })
            .into_iter()
            .collect();
        kinds.extend(state_event(
            original.todo.as_ref().map(|t| (t.state, t.derived_state())),
            &item,
        ));
        docs.extend(prepare(
            store,
            &mut item,
            Some((&original, hash)),
            kinds,
            actor,
            Some(&window),
        )?);
        Ok(docs)
    })?;
    changes.pop().ok_or(OpError::NotFound(*id))
}

fn affected(
    index: &Index,
    root: ItemId,
    mode: DeleteMode,
) -> Result<BTreeMap<ItemId, Hash>, OpError> {
    let mut children = BTreeMap::<ItemId, Vec<ItemId>>::new();
    for entry in index.entries() {
        if let Some(parent) = entry.parent {
            children.entry(parent).or_default().push(entry.id);
        }
    }
    let mut versions = BTreeMap::new();
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        let hash = index.get(&id).ok_or(OpError::NotFound(id))?.hash;
        if versions.insert(id, hash).is_some() {
            return Err(OpError::Cycle { item: root });
        }
        if (mode == DeleteMode::Subtree || id == root)
            && let Some(kids) = children.get(&id)
        {
            pending.extend(kids);
        }
    }
    Ok(versions)
}

struct ReparentChild {
    original: Item,
    item: Item,
    hash: Hash,
    budget: usize,
    kinds: Vec<EventKind>,
}

fn position_children(
    children: &mut [ReparentChild],
    initial: &PositionWindow,
) -> Result<(), OpError> {
    // Prefer fractional keys. If a later child cannot fit, restart at the original
    // lower boundary. Choosing the least feasible slot at every step leaves every
    // subsequent child at least as much room as any other assignment would.
    let mut assign = |prefer_midpoint: bool| {
        let mut window = initial.clone();
        for child in &mut *children {
            let id = child.item.id;
            let preferred = if prefer_midpoint {
                Some(gap(id, window.left.as_ref(), window.right.as_ref())?)
                    .filter(|key| key.as_str().len() <= child.budget)
            } else {
                None
            };
            let Some(key) = preferred.or_else(|| window.least_key(id, child.budget)) else {
                // Distinguish a completely empty interval from one that only admits
                // keys too large for this document.
                gap(id, window.left.as_ref(), window.right.as_ref())?;
                return Err(StoreError::TooLarge {
                    limit: MAX_DOC_BYTES,
                }
                .into());
            };
            window.left = Some((key.clone(), id));
            child.item.position = key;
        }
        Ok(())
    };
    assign(true).or_else(|_| assign(false))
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
    let expected = affected(index, *id, mode)?;
    tree_commit(store, actor, |live, _| {
        for (key, hash) in &expected {
            let path = DocPath::item(key);
            let actual = match live.get(key) {
                Some(entry) => Some(entry.hash),
                // An unreadable item is missing from the index but is not absent on disk.
                None => store.read(&path)?.map(|d| d.1),
            };
            check(&path, actual, Expect::Hash(*hash))?;
        }
        let current = affected(live, *id, mode)?;
        if let Some((key, hash)) = current.iter().find(|(key, _)| !expected.contains_key(key)) {
            return Err(StoreError::Stale {
                path: DocPath::item(key),
                current: Some(*hash),
            }
            .into());
        }
        let root = live.get(id).ok_or(OpError::NotFound(*id))?;
        let mut writes = Vec::new();
        let mut deleted = expected.clone();
        if mode == DeleteMode::Reparent && expected.len() > 1 {
            writes.extend(tree_dependencies(live, *id, root.parent, true));
            let peers = siblings(live, root.parent, *id);
            let split = peers.partition_point(|s| s < &(root.position.clone(), *id));
            let (lower, upper) = peers.split_at(split);
            let window = PositionWindow {
                left: lower.last().cloned(),
                right: upper.first().cloned(),
            };
            let mut children = Vec::new();
            for (_, child) in siblings(live, Some(*id), *id) {
                let hash = expected[&child];
                let (mut item, _) = checked_item(store, &child, Expect::Hash(hash))?;
                let original = item.clone();
                check_parent(live, child, root.parent)?;
                item.parent = root.parent;
                item.updated = jiff::Timestamp::now();
                // Measure after changing parent and normalizing, but retain the old state
                // transition for the event log when normalization repairs stored data.
                let mut kinds = vec![EventKind::Moved {
                    parent: root.parent,
                }];
                kinds.extend(state_event(
                    item.todo.as_ref().map(|t| (t.state, t.derived_state())),
                    &item,
                ));
                item.normalize();
                validate_item(&item)?;
                let budget = key_budget(&item, item.to_bytes().len());
                children.push(ReparentChild {
                    original,
                    item,
                    hash,
                    budget,
                    kinds,
                });
                deleted.remove(&child);
            }
            position_children(&mut children, &window)?;
            for mut child in children {
                writes.extend(prepare(
                    store,
                    &mut child.item,
                    Some((&child.original, child.hash)),
                    child.kinds,
                    actor,
                    None,
                )?);
            }
        }
        for (key, hash) in deleted {
            writes.push(BatchDoc {
                path: DocPath::item(&key),
                expected: Some(hash),
                action: BatchAction::Delete,
            });
            let path = DocPath::events(&key);
            let expected = store.read(&path)?.map(|(_, h)| h);
            writes.push(BatchDoc {
                path,
                expected,
                action: BatchAction::Delete,
            });
        }
        Ok(writes)
    })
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
    change(store, id, expect, actor, |item| {
        let at = item.updated;
        let todo = todo(item)?;
        let i = stage_index(*id, todo, stage)?;
        let s = &mut todo.stages[i];
        let from = s.status;
        let event = stage_event(stage, from, status);
        if event.is_some() {
            s.status = status;
            s.updated = Some(at);
        }
        Ok(event)
    })
}

/// Cancels a todo (`true`) or reopens it (`false`; the state is then derived again).
pub fn set_cancelled(
    store: &Store,
    id: &ItemId,
    cancelled: bool,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    change(store, id, expect, actor, |item| {
        todo(item)?.state = if cancelled {
            TodoState::Cancelled
        } else {
            TodoState::Open
        };
        Ok(None)
    })
}

/// Adds a resource to an item and returns its new id. The address is rewritten before it is
/// validated (M11, `DESIGN.md` §4.2): blanks and line breaks around or inside it go, and what
/// a browser would percent-encode is stored percent-encoded.
pub fn add_resource(
    store: &Store,
    id: &ItemId,
    new: NewResource,
    expect: Expect,
    actor: &str,
) -> Result<(String, Change), OpError> {
    let mut resource_id = String::new();
    let change = change(store, id, expect, actor, |item| {
        resource_id = fresh_id(item);
        item.resources.push(Resource {
            id: resource_id.clone(),
            url: crate::item::address_as_pasted(&new.url),
            file: None,
            git: None,
            git_ref: None,
            git_pin: None,
            title: new.title,
            note: new.note,
            archive: None,
            archived_at: None,
            extra: Default::default(),
        });
        Ok(None)
    })?;
    Ok((resource_id, change))
}

/// What `edit_resource` changes; a `None` field is left as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResourcePatch {
    /// A link's new address, an absolute `http` or `https` URL.
    pub url: Option<String>,
    /// `Some(None)`, or a title of blanks, removes the title.
    pub title: Option<Option<String>>,
}

/// Changes a link's address and the title of a resource in one write that checks `expect`.
/// A new address is rewritten as `add_resource` does, and drops the archived copy (`archive`,
/// `archived_at`; the blob stays) when it differs from the stored one afterwards, the stored
/// one taken in the rule's form too: a readable address that only needs rewriting is rewritten
/// and keeps its copy. `Ok(None)`: the patch changes nothing and nothing is written.
pub fn edit_resource(
    store: &Store,
    id: &ItemId,
    resource: &str,
    patch: ResourcePatch,
    expect: Expect,
    actor: &str,
) -> Result<Option<Change>, OpError> {
    let (mut probe, _) = checked_item(store, id, expect)?;
    if !patch_resource(&mut probe, resource, &patch)? {
        return Ok(None);
    }
    change(store, id, expect, actor, |item| {
        patch_resource(item, resource, &patch)?;
        Ok(None)
    })
    .map(Some)
}

// Applies the patch and reports whether the resource differs afterwards.
fn patch_resource(item: &mut Item, resource: &str, patch: &ResourcePatch) -> Result<bool, OpError> {
    let i = resource_index(item, resource)?;
    if item.resources[i].kind() == ResourceKind::Repository {
        return Err(invalid(
            &format!("resources[{i}].git"),
            "a repository is not a link or a file; edit it as a repository",
        ));
    }
    let is_file = item.resources[i].kind() == ResourceKind::File;
    if is_file && patch.url.is_some() {
        return Err(invalid(
            &format!("resources[{i}].url"),
            "a file has no address",
        ));
    }
    let title = match &patch.title {
        None => None,
        Some(title) => {
            let title = title.as_deref().filter(|t| !t.trim().is_empty());
            let key = format!("resources[{i}].title");
            if let Some(t) = title {
                if t.contains(['\r', '\n']) {
                    return Err(invalid(&key, "expected one line"));
                }
                let max = crate::limits::MAX_TITLE_CHARS;
                if t.chars().count() > max {
                    return Err(invalid(&key, format!("expected at most {max} characters")));
                }
            } else if is_file {
                return Err(invalid(&key, "a file needs a title"));
            }
            Some(title.map(str::to_owned))
        }
    };
    let r = &mut item.resources[i];
    let mut changed = false;
    if let Some(title) = title
        && r.title != title
    {
        r.title = title;
        changed = true;
    }
    if let Some(url) = patch.url.as_deref().map(crate::item::address_as_pasted)
        && r.url != url
    {
        // A stored address that is readable but not in the rule's form (it came by sync or a
        // hand edit) and means the same address is written in the rule's form; its copy stays.
        if crate::item::address_as_pasted(&r.url) != url {
            r.archive = None;
            r.archived_at = None;
        }
        r.url = url;
        changed = true;
    }
    Ok(changed)
}

/// Removes the resource with the id `resource`. The archived blob, if any, stays in the store.
pub fn remove_resource(
    store: &Store,
    id: &ItemId,
    resource: &str,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    change(store, id, expect, actor, |item| {
        let i = resource_index(item, resource)?;
        item.resources.remove(i);
        Ok(None)
    })
}

fn resource_index(item: &Item, resource: &str) -> Result<usize, OpError> {
    item.resources
        .iter()
        .position(|r| r.id == resource)
        .ok_or_else(|| OpError::UnknownResource {
            item: item.id,
            resource: resource.into(),
        })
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
    change(store, id, expect, actor, |item| {
        let i = resource_index(item, resource)?;
        let r = &mut item.resources[i];
        match r.kind() {
            ResourceKind::File => {
                return Err(invalid(
                    &format!("resources[{i}].archive"),
                    "a file has no archived copy",
                ));
            }
            ResourceKind::Repository => {
                return Err(invalid(
                    &format!("resources[{i}].archive"),
                    "a repository has no archived copy",
                ));
            }
            ResourceKind::Link => {}
        }
        let refreshed = r.archive != Some(*blob)
            || r.archived_at
                .is_none_or(|at| at.as_second() != item.updated.as_second());
        r.archive = Some(*blob);
        r.archived_at = Some(item.updated);
        if r.title.is_none() {
            r.title = title.map(str::to_owned);
        }
        Ok(refreshed.then(|| EventKind::Archived {
            resource: resource.into(),
        }))
    })
}

/// What `add_repository` needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRepository {
    /// The address and the branch or tag, as `RepoInput::parse` gives them.
    pub input: RepoInput,
    /// Optional title, one line.
    pub title: Option<String>,
    /// Optional Markdown note.
    pub note: Option<String>,
}

/// What `edit_repository` changes; a `None` field is left as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepositoryPatch {
    /// The new address.
    pub address: Option<String>,
    /// The new branch or tag; `Some(None)`, or one of blanks, is the default branch.
    pub git_ref: Option<Option<String>>,
    /// `Some(None)`, or a title of blanks, removes the title.
    pub title: Option<Option<String>>,
    /// `Some(None)`, or a note of blanks, removes the note.
    pub note: Option<Option<String>>,
}

/// The commit that `pin_repository` writes, with the address and the reference it was found for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinChange {
    /// The address as the caller read it.
    pub address: String,
    /// The branch or tag as the caller read it.
    pub git_ref: Option<String>,
    /// `Some`: the commit to pin to; `None`: clear the pin.
    pub pin: Option<String>,
}

fn trimmed(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|t| !t.is_empty())
}

// `Some(Some(_))` and `Some(None)` of a patch field, with the ends trimmed and blanks absent.
fn cleaned(field: &Option<Option<String>>) -> Option<Option<&str>> {
    field.as_ref().map(|v| v.as_deref().and_then(trimmed))
}

fn check_repository_title(i: usize, title: &str) -> Result<(), OpError> {
    let key = format!("resources[{i}].title");
    if title.contains(['\r', '\n']) {
        return Err(invalid(&key, "expected one line"));
    }
    let max = crate::limits::MAX_TITLE_CHARS;
    if title.chars().count() > max {
        return Err(invalid(&key, format!("expected at most {max} characters")));
    }
    Ok(())
}

fn not_a_repository(i: usize, kind: ResourceKind) -> OpError {
    let what = if kind == ResourceKind::File {
        "a file"
    } else {
        "a link"
    };
    invalid(
        &format!("resources[{i}].git"),
        format!("{what} is not a repository"),
    )
}

/// Adds a repository to an item and returns the new resource's id: the address and the branch
/// or tag of `new`, its title and note, and no pin. One write that checks `expect`; the shared
/// write path raises `noted.toml` to schema 3 in the same batch when the store is below it.
/// The ends of every text are trimmed and a blank one is absent; the address and the reference
/// are checked here (`resources[n].git`, `resources[n].git_ref`) and the address is stored as
/// typed. A repository that equals one the item has is added again.
pub fn add_repository(
    store: &Store,
    id: &ItemId,
    new: NewRepository,
    expect: Expect,
    actor: &str,
) -> Result<(String, Change), OpError> {
    let mut resource_id = String::new();
    let change = change(store, id, expect, actor, |item| {
        let i = item.resources.len();
        let address = new.input.address.trim();
        check_address(address).map_err(|e| invalid(&format!("resources[{i}].git"), e))?;
        let git_ref = new.input.git_ref.as_deref().and_then(trimmed);
        if let Some(git_ref) = git_ref {
            check_ref(git_ref).map_err(|e| invalid(&format!("resources[{i}].git_ref"), e))?;
        }
        let title = new.title.as_deref().and_then(trimmed);
        if let Some(title) = title {
            check_repository_title(i, title)?;
        }
        resource_id = fresh_id(item);
        item.resources.push(Resource {
            id: resource_id.clone(),
            url: String::new(),
            file: None,
            git: Some(address.to_owned()),
            git_ref: git_ref.map(str::to_owned),
            git_pin: None,
            title: title.map(str::to_owned),
            note: new.note.as_deref().and_then(trimmed).map(str::to_owned),
            archive: None,
            archived_at: None,
            extra: Default::default(),
        });
        Ok(None)
    })?;
    Ok((resource_id, change))
}

/// Changes the address, the branch or tag, the title and the note of a repository in one write
/// that checks `expect`. A new address or reference is checked; a part that equals the stored
/// one is not, so a stored address that fails its check stays byte for byte while the title or
/// the note is edited. When the address or the reference changes, the pin is dropped in the
/// same write. `Ok(None)`: the patch changes nothing and nothing is written.
pub fn edit_repository(
    store: &Store,
    id: &ItemId,
    resource: &str,
    patch: RepositoryPatch,
    expect: Expect,
    actor: &str,
) -> Result<Option<Change>, OpError> {
    let (mut probe, seen) = checked_item(store, id, expect)?;
    if !patch_repository(&mut probe, resource, &patch)? {
        return Ok(None);
    }
    change(store, id, Expect::Hash(seen), actor, |item| {
        patch_repository(item, resource, &patch)?;
        Ok(None)
    })
    .map(Some)
}

// Applies the patch and reports whether the resource differs afterwards.
fn patch_repository(
    item: &mut Item,
    resource: &str,
    patch: &RepositoryPatch,
) -> Result<bool, OpError> {
    let i = resource_index(item, resource)?;
    let r = &mut item.resources[i];
    if r.kind() != ResourceKind::Repository {
        return Err(not_a_repository(i, r.kind()));
    }
    let address = patch
        .address
        .as_deref()
        .map(str::trim)
        .filter(|a| Some(*a) != r.git.as_deref().map(str::trim));
    if let Some(address) = address {
        check_address(address).map_err(|e| invalid(&format!("resources[{i}].git"), e))?;
    }
    let git_ref = cleaned(&patch.git_ref).filter(|g| *g != r.git_ref.as_deref().and_then(trimmed));
    if let Some(Some(git_ref)) = git_ref {
        check_ref(git_ref).map_err(|e| invalid(&format!("resources[{i}].git_ref"), e))?;
    }
    let title = cleaned(&patch.title).filter(|t| *t != r.title.as_deref());
    if let Some(Some(title)) = title {
        check_repository_title(i, title)?;
    }
    let note = cleaned(&patch.note).filter(|n| *n != r.note.as_deref());

    let moved = address.is_some() || git_ref.is_some();
    if let Some(address) = address {
        r.git = Some(address.to_owned());
    }
    if let Some(git_ref) = git_ref {
        r.git_ref = git_ref.map(str::to_owned);
    }
    if moved {
        r.git_pin = None;
    }
    if let Some(title) = title {
        r.title = title.map(str::to_owned);
    }
    if let Some(note) = note {
        r.note = note.map(str::to_owned);
    }
    Ok(moved || title.is_some() || note.is_some())
}

/// Sets or clears the pin of a repository: the commit that its reference is pinned to. This is
/// the only op that writes `git_pin`. One write that checks `expect`. The address and the
/// reference of `change` must be the stored ones (`the reference changed`), so that a commit
/// found for one reference is never written under another; the pin must pass `check_pin`.
/// `Ok(None)`: the pin is what is stored and nothing is written.
pub fn pin_repository(
    store: &Store,
    id: &ItemId,
    resource: &str,
    change: PinChange,
    expect: Expect,
    actor: &str,
) -> Result<Option<Change>, OpError> {
    let (mut probe, seen) = checked_item(store, id, expect)?;
    if !set_pin(&mut probe, resource, &change)? {
        return Ok(None);
    }
    self::change(store, id, Expect::Hash(seen), actor, |item| {
        set_pin(item, resource, &change)?;
        Ok(None)
    })
    .map(Some)
}

fn set_pin(item: &mut Item, resource: &str, change: &PinChange) -> Result<bool, OpError> {
    let i = resource_index(item, resource)?;
    let r = &mut item.resources[i];
    if r.kind() != ResourceKind::Repository {
        return Err(not_a_repository(i, r.kind()));
    }
    if r.git.as_deref() != Some(change.address.as_str()) || r.git_ref != change.git_ref {
        return Err(invalid(
            &format!("resources[{i}].git"),
            "the reference changed",
        ));
    }
    if let Some(pin) = &change.pin {
        check_pin(pin).map_err(|e| invalid(&format!("resources[{i}].git_pin"), e))?;
    }
    if r.git_pin == change.pin {
        return Ok(false);
    }
    r.git_pin = change.pin.clone();
    Ok(true)
}

/// Reads a workflow and its hash; `None` when the store has no workflow with this slug.
pub fn load_workflow(store: &Store, slug: &str) -> Result<Option<(Workflow, Hash)>, OpError> {
    let path = DocPath::workflow(slug).map_err(|e| invalid("slug", e))?;
    store
        .read(&path)?
        .map(|(bytes, hash)| {
            Workflow::parse(&bytes)
                .map(|w| (w, hash))
                .map_err(|error| OpError::Unreadable { path, error })
        })
        .transpose()
}

/// Every workflow of the store with its slug, in slug order. Files that do not parse are
/// left out.
pub fn list_workflows(store: &Store) -> Result<Vec<(String, Workflow)>, OpError> {
    let mut result = Vec::new();
    for (path, _) in store.list()? {
        if let Some(slug) = path.workflow_slug() {
            match load_workflow(store, slug) {
                Ok(Some((workflow, _))) => result.push((slug.to_owned(), workflow)),
                Ok(None)
                | Err(OpError::Unreadable { .. })
                | Err(OpError::Store(StoreError::TooLarge { .. })) => (),
                Err(err) => return Err(err),
            }
        }
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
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
    let current = checked_doc(store, &path, expect)?.map(|(_, hash)| hash);
    let bytes = workflow.to_bytes();
    Workflow::parse(&bytes).map_err(|e| invalid("workflow", e))?;
    let doc = write_doc(path, current, bytes)?;
    apply(store, vec![doc], actor)?
        .into_iter()
        .next()
        .ok_or_else(|| StoreError::Io(std::io::Error::other("missing workflow change")).into())
}

/// The requested position of a card in its destination column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardSlot {
    Top,
    End,
    Before(ItemId),
    After(ItemId),
    Rank(Option<PosKey>),
}
/// A workflow stage addressed by stable id or observed row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageKey {
    Id(String),
    Row(usize),
}
/// A change to one workflow’s stage list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowEdit {
    Add {
        name: String,
        after: Option<StageKey>,
    },
    Rename {
        stage: StageKey,
        name: String,
    },
    Describe {
        stage: StageKey,
        description: Option<String>,
    },
    SetNeeds {
        stage: StageKey,
        needs: Vec<StageKey>,
    },
    Move {
        stage: StageKey,
        to: usize,
    },
    Remove {
        stage: StageKey,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! { pub(super) static NEXT_CHANGE_TIME: std::cell::Cell<Option<jiff::Timestamp>> = const { std::cell::Cell::new(None) }; }

    #[test]
    fn no_rank_names_the_neighbours_and_the_recovery_move() {
        let b = ItemId::from_parts(0, 1);
        let a = ItemId::from_parts(0, 2);
        for (before, after, message) in [
            (
                Some(b),
                Some(a),
                format!("no place between {b} and {a}; move {a} further down first"),
            ),
            (
                None,
                Some(a),
                format!("no place above {a}; move {a} further down first"),
            ),
            (
                Some(b),
                None,
                format!("no place below {b}; move {b} further up first"),
            ),
        ] {
            assert_eq!(OpError::NoRank { before, after }.to_string(), message);
        }
    }

    #[test]
    fn same_second_archive_retry_is_silent_and_later_refresh_is_logged() {
        let (_dir, s) = setup();
        let id = add(&s, None);
        let (rid, _) = add_resource(
            &s,
            &id,
            NewResource {
                url: "https://example.org/".into(),
                ..Default::default()
            },
            Expect::Any,
            "tester",
        )
        .unwrap();
        let path = DocPath::events(&id);
        let prefix = b"opaque\xff";
        s.write(&path, prefix, Expect::Any, "tester").unwrap();
        let at = "2026-12-15T12:00:00Z".parse().unwrap();
        let later = "2026-12-15T12:00:01Z".parse().unwrap();
        let blob = Hash::of(b"content");
        let archive = |time, expect| {
            NEXT_CHANGE_TIME.set(Some(time));
            set_archive(&s, &id, &rid, &blob, None, expect, "tester").unwrap()
        };
        let first = archive(at, Expect::Any);
        let hash = first.hash.unwrap();
        let history = s.read(&path).unwrap().unwrap().0;
        let head = s.plan_head().unwrap();
        assert_eq!(archive(at, Expect::Hash(hash)), first);
        assert_eq!(s.read(&path).unwrap().unwrap().0, history);
        assert_eq!(s.plan_head().unwrap(), head);
        assert_ne!(archive(later, Expect::Hash(hash)).hash, Some(hash));
        let log = s.read(&path).unwrap().unwrap().0;
        assert!(log.starts_with(&history));
        assert!(history.starts_with(prefix));
        let events = crate::events::parse(&log);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].at, later);
        assert!(
            events
                .iter()
                .all(|e| matches!(&e.kind,EventKind::Archived{resource} if resource==&rid))
        );
    }

    // Interleave exactly one competing writer after a public op has finished planning.
    thread_local! { static BEFORE_COMMIT: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) }; }

    pub(super) fn run_before_commit() {
        if let Some(run) = BEFORE_COMMIT.take() {
            run();
        }
    }

    pub(super) fn interleave(run: impl FnOnce() + 'static) {
        BEFORE_COMMIT.set(Some(Box::new(run)));
    }

    fn setup() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "operations").unwrap();
        (dir, store)
    }

    #[test]
    fn oversized_replacement_reports_its_live_version_without_writing() {
        let (_dir, store) = setup();
        let id = add(&store, None);
        let path = DocPath::item(&id);
        let (_, shown) = load_item(&store, &id).unwrap();
        std::fs::File::create(store.dir().join(path.as_str()))
            .unwrap()
            .set_len(MAX_DOC_BYTES + 1)
            .unwrap();
        let before = store.preview_snapshot().unwrap();
        let actual = before.docs[&path];
        let error =
            |expect| update_item(&store, &id, ItemPatch::default(), expect, "test").unwrap_err();
        for expect in [Expect::Hash(shown), Expect::Absent] {
            assert!(
                matches!(error(expect),OpError::Store(StoreError::Stale{path:p,current}) if p==path && current==Some(actual))
            );
        }
        for expect in [Expect::Hash(actual), Expect::Any] {
            assert!(matches!(
                error(expect),
                OpError::Store(StoreError::TooLarge {
                    limit: MAX_DOC_BYTES
                })
            ));
        }
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }

    #[test]
    fn raised_item_edit_allows_marker_rename_but_rechecks_schema_under_lock() {
        let (_dir, store) = setup();
        let id = add(&store, None);
        let (mut item, hash) = load_item(&store, &id).unwrap();
        item.todo.as_mut().unwrap().stages[0].note = Some("line\nnext".into());
        save_edited_item(&store, &id, &item.to_bytes(), hash, "editor").unwrap();
        let mut config = store.config().unwrap();
        assert_eq!(config.schema, 2);
        let marker = DocPath::config();
        let path = DocPath::item(&id);
        let edit_title = |title: &str, hash| {
            update_item(
                &store,
                &id,
                ItemPatch {
                    title: Some(title.into()),
                    ..Default::default()
                },
                Expect::Hash(hash),
                "editor",
            )
        };

        let mut expected = store.preview_snapshot().unwrap();
        let hash = expected.docs[&path];
        config.name = "renamed".into();
        let renamed = config.to_bytes();
        expected.docs.insert(marker.clone(), Hash::of(&renamed));
        let writer = store.clone();
        interleave(move || {
            writer
                .write(&DocPath::config(), &renamed, Expect::Any, "other")
                .unwrap();
        });
        let change = edit_title("new title", hash).unwrap();
        let (saved, hash) = load_item(&store, &id).unwrap();
        assert_eq!(saved.title, "new title");
        assert_eq!(change.hash, Some(hash));
        expected.docs.insert(path, hash);
        expected.head += 2;
        assert_eq!(store.preview_snapshot().unwrap(), expected);

        // A hand edit bypasses schema monotonicity and does not move the journal head.
        // Admission must still compare the item with the marker now on disk.
        config.schema = crate::config::MIN_SCHEMA;
        let lowered = config.to_bytes();
        let file = store.dir().join(marker.as_str());
        expected.docs.insert(marker, Hash::of(&lowered));
        interleave(move || std::fs::write(file, lowered).unwrap());
        assert!(
            matches!(edit_title("refused",hash), Err(OpError::Store(StoreError::NeedsSchema{path, needs: 2, states: 1})) if path==DocPath::item(&id))
        );
        assert_eq!(store.preview_snapshot().unwrap(), expected);
    }

    #[test]
    fn stale_marker_refuses_first_item_raise_including_its_event() {
        let (_dir, store) = setup();
        let id = add(&store, None);
        let (mut item, hash) = load_item(&store, &id).unwrap();
        item.tags = vec!["work".into()];
        item.todo.as_mut().unwrap().stages[0].note = Some("line\nnext".into());
        let path = DocPath::config();
        let (mut config, config_hash) = load_config(&store).unwrap();
        config.name = "other".into();
        let changed = config.to_bytes();
        let writer = store.clone();
        let mut before = store.preview_snapshot().unwrap();
        before.docs.insert(path.clone(), Hash::of(&changed));
        interleave(move || {
            writer
                .write(
                    &DocPath::config(),
                    &changed,
                    Expect::Hash(config_hash),
                    "other",
                )
                .unwrap();
        });
        let error = save_edited_item(&store, &id, &item.to_bytes(), hash, "editor").unwrap_err();
        assert!(
            matches!(error, OpError::Store(StoreError::Stale{ path: p, current }) if p == path && current == Some(before.docs[&path]))
        );
        before.head += 1;
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }

    #[test]
    fn doctor_replans_on_changed_marker_or_scanned_document() {
        let (_dir, store) = setup();
        let workflow = DocPath::workflow("simple").unwrap();
        let mut raw = store.read(&workflow).unwrap().unwrap().0;
        let original = raw.clone();
        raw.extend_from_slice(b"needs=[]\n");
        std::fs::write(store.dir().join(workflow.as_str()), &raw).unwrap();
        let mut before = store.preview_snapshot().unwrap();
        let file = store.dir().join(workflow.as_str());
        before.docs.insert(workflow, Hash::of(&original));
        interleave(move || std::fs::write(file, original).unwrap());
        // The head did not move; only the collected document's hash invalidates the plan.
        assert_eq!(raise_schema(&store, "doctor").unwrap(), None);
        assert_eq!(store.preview_snapshot().unwrap(), before);

        let path = DocPath::config();
        let raw = String::from_utf8(store.read(&path).unwrap().unwrap().0).unwrap();
        let raw = format!("{raw}\n[labels.old]\n");
        let file = store.dir().join(path.as_str());
        std::fs::write(&file, &raw).unwrap();
        let edit = raw.replace("labels.old", "labels.new");
        let expected = edit.replace("schema = 1", "schema = 2");
        interleave(move || std::fs::write(file, edit).unwrap());
        assert_eq!(raise_schema(&store, "doctor").unwrap().unwrap().path, path);
        before.docs.insert(path, Hash::of(expected.as_bytes()));
        assert_eq!(store.preview_snapshot().unwrap().docs, before.docs);
    }

    #[test]
    fn doctor_stops_after_max_plan_attempts_with_only_the_competing_writes() {
        use crate::limits::MAX_PLAN_ATTEMPTS;
        fn move_head(store: Store, log: DocPath, attempt: usize) {
            interleave(move || {
                store
                    .write(&log, attempt.to_string().as_bytes(), Expect::Any, "other")
                    .unwrap();
                if attempt < MAX_PLAN_ATTEMPTS {
                    move_head(store, log, attempt + 1);
                }
            });
        }
        let (_dir, store) = setup();
        let path = DocPath::config();
        let mut raw = store.read(&path).unwrap().unwrap().0;
        raw.extend_from_slice(b"\n[board]\n");
        std::fs::write(store.dir().join(path.as_str()), &raw).unwrap();
        let log = DocPath::events(&ItemId::generate());
        let mut before = store.preview_snapshot().unwrap();
        move_head(store.clone(), log.clone(), 1);
        assert!(
            matches!(raise_schema(&store,"doctor"),Err(OpError::Store(StoreError::Stale{path:p,current})) if p==path && current==Some(Hash::of(&raw)))
        );
        before
            .docs
            .insert(log, Hash::of(MAX_PLAN_ATTEMPTS.to_string().as_bytes()));
        before.head += MAX_PLAN_ATTEMPTS as u64;
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }

    fn add(store: &Store, parent: Option<ItemId>) -> ItemId {
        create_item(
            store,
            &Index::build(store).unwrap(),
            NewItem {
                title: "test todo".into(),
                kind: Kind::Todo,
                place: Placement::Last(parent),
                ..Default::default()
            },
            "creator",
        )
        .unwrap()
        .0
    }

    #[test]
    fn competing_log_append_rejects_the_entire_stage_edit() {
        let (_dir, s) = setup();
        let id = add(&s, None);
        let (item, hash) = load_item(&s, &id).unwrap();
        let stage = &item.todo.unwrap().stages[0].id;
        let path = DocPath::events(&id);
        let (mut log, h) = s.read(&path).unwrap().unwrap();
        log.extend_from_slice(b"independent event\n");
        let writer = s.clone();
        let observed = log.clone();
        let seq = s.plan_head().unwrap();
        interleave(move || {
            writer
                .write(&DocPath::events(&id), &observed, Expect::Hash(h), "other")
                .unwrap();
        });
        assert!(
            set_stage(
                &s,
                &id,
                stage,
                StageStatus::Done,
                Expect::Hash(hash),
                "stage"
            )
            .unwrap_err()
            .is_stale()
        );
        assert_eq!(s.read(&path).unwrap().unwrap().0, log);
        assert_eq!(load_item(&s, &id).unwrap().1, hash);
        assert_eq!(s.plan_head().unwrap(), seq + 1);
    }

    #[test]
    fn competing_descendant_edit_cannot_partially_delete_or_reparent() {
        for mode in [DeleteMode::Subtree, DeleteMode::Reparent] {
            let (_dir, s) = setup();
            let root = add(&s, None);
            let first = add(&s, Some(root));
            let second = add(&s, Some(root));
            let index = Index::build(&s).unwrap();
            let before = s.list().unwrap();
            let seq = s.plan_head().unwrap();
            let writer = s.clone();
            interleave(move || {
                update_item(
                    &writer,
                    &second,
                    ItemPatch {
                        title: Some("concurrent edit".into()),
                        ..Default::default()
                    },
                    Expect::Any,
                    "other",
                )
                .unwrap();
            });
            assert!(
                delete_item(&s, &index, &root, mode, "delete")
                    .unwrap_err()
                    .is_stale()
            );
            for (p, h) in before {
                if p != DocPath::item(&second) {
                    assert_eq!(s.read(&p).unwrap().unwrap().1, h);
                }
            }
            assert_eq!(load_item(&s, &second).unwrap().0.parent, Some(root));
            assert_eq!(load_item(&s, &first).unwrap().0.parent, Some(root));
            assert_eq!(s.plan_head().unwrap(), seq + 1);
        }
    }

    #[test]
    fn reciprocal_moves_and_editor_reparents_cannot_create_a_cycle() {
        for editor in [false, true] {
            let (_dir, s) = setup();
            let a = add(&s, None);
            let b = add(&s, None);
            let index = Index::build(&s).unwrap();
            let writer = s.clone();
            let (mut draft, hash) = load_item(&s, &a).unwrap();
            draft.parent = Some(b);
            interleave(move || {
                move_item(
                    &writer,
                    &Index::build(&writer).unwrap(),
                    &b,
                    Placement::Last(Some(a)),
                    Expect::Any,
                    "other",
                )
                .unwrap();
            });
            let err = if editor {
                save_edited_item(&s, &a, &draft.to_bytes(), hash, "editor").unwrap_err()
            } else {
                move_item(
                    &s,
                    &index,
                    &a,
                    Placement::Last(Some(b)),
                    Expect::Any,
                    "move",
                )
                .unwrap_err()
            };
            assert!(err.is_stale());
            assert_eq!(load_item(&s, &a).unwrap().1, hash);
            assert_eq!(load_item(&s, &b).unwrap().0.parent, Some(a));
        }
    }

    #[test]
    fn unchanged_editor_draft_checks_hash_at_commit() {
        let (_dir, s) = setup();
        let id = add(&s, None);
        let writer = s.clone();
        let (bytes, hash) = s.read(&DocPath::item(&id)).unwrap().unwrap();
        interleave(move || {
            update_item(
                &writer,
                &id,
                ItemPatch {
                    title: Some("intervening edit".into()),
                    ..Default::default()
                },
                Expect::Any,
                "other",
            )
            .unwrap();
        });
        assert!(
            save_edited_item(&s, &id, &bytes, hash, "editor")
                .unwrap_err()
                .is_stale()
        );
        assert_eq!(load_item(&s, &id).unwrap().0.title, "intervening edit");
    }

    #[test]
    fn child_added_after_tree_scan_invalidates_deletion() {
        let (_dir, s) = setup();
        let root = add(&s, None);
        let index = Index::build(&s).unwrap();
        let writer = s.clone();
        interleave(move || {
            add(&writer, Some(root));
        });
        assert!(
            delete_item(&s, &index, &root, DeleteMode::Subtree, "delete")
                .unwrap_err()
                .is_stale()
        );
        let live = Index::build(&s).unwrap();
        assert_eq!(
            live.get(&root).unwrap().hash,
            index.get(&root).unwrap().hash
        );
        assert_eq!(live.children(&root).len(), 1);
    }

    #[test]
    fn relative_placement_guards_the_snapshot_parent() {
        for remove in [false, true] {
            let (_dir, s) = setup();
            let a = add(&s, None);
            let b = add(&s, None);
            let p = add(&s, None);
            let index = Index::build(&s).unwrap();
            let hash = index.get(&a).unwrap().hash;
            let writer = s.clone();
            let snapshot = Index::build(&s).unwrap();
            let a_log = s.read(&DocPath::events(&a)).unwrap();
            let head = s.plan_head().unwrap();
            interleave(move || {
                if remove {
                    delete_item(&writer, &snapshot, &b, DeleteMode::Subtree, "other").unwrap();
                } else {
                    move_item(
                        &writer,
                        &snapshot,
                        &b,
                        Placement::First(Some(p)),
                        Expect::Any,
                        "other",
                    )
                    .unwrap();
                }
            });
            let err = move_item(
                &s,
                &index,
                &a,
                Placement::After(b),
                Expect::Hash(hash),
                "move",
            )
            .unwrap_err();
            let current = s.read(&DocPath::item(&b)).unwrap().map(|d| d.1);
            let stale = |err: OpError| matches!(err,OpError::Store(StoreError::Stale{path,current:h}) if path==DocPath::item(&b) && h==current);
            assert!(stale(err));
            let new = NewItem {
                title: "relative".into(),
                place: Placement::Before(b),
                ..Default::default()
            };
            assert!(stale(create_item(&s, &index, new, "create").unwrap_err()));
            assert!(stale(
                move_item(
                    &s,
                    &index,
                    &a,
                    Placement::Before(b),
                    Expect::Hash(hash),
                    "move"
                )
                .unwrap_err()
            ));
            assert_eq!(s.plan_head().unwrap(), head + 2);
            assert_eq!(load_item(&s, &a).unwrap().1, hash);
            assert_eq!(s.read(&DocPath::events(&a)).unwrap(), a_log);
            if !remove {
                move_item(
                    &s,
                    &Index::build(&s).unwrap(),
                    &a,
                    Placement::After(b),
                    Expect::Hash(hash),
                    "move",
                )
                .unwrap();
                assert_eq!(load_item(&s, &a).unwrap().0.parent, Some(p));
            }
        }
    }

    #[test]
    fn last_child_creation_replans_after_a_concurrent_insert() {
        let (_dir, s) = setup();
        let root = add(&s, None);
        let writer = s.clone();
        interleave(move || {
            add(&writer, Some(root));
        });
        let id = add(&s, Some(root));
        let live = Index::build(&s).unwrap();
        assert_eq!(live.children(&root).len(), 2);
        assert_eq!(live.children(&root)[1], id);
    }

    #[test]
    fn creation_checks_config_and_template_bytes() {
        for config in [true, false] {
            let (_dir, s) = setup();
            let index = Index::build(&s).unwrap();
            let writer = s.clone();
            interleave(move || {
                if config {
                    let path = DocPath::config();
                    let (mut bytes, hash) = writer.read(&path).unwrap().unwrap();
                    bytes.extend_from_slice(b"\n# concurrent edit\n");
                    writer
                        .write(&path, &bytes, Expect::Hash(hash), "other")
                        .unwrap();
                } else {
                    let mut w = Workflow::simple();
                    w.name = "Changed".into();
                    save_workflow(&writer, "simple", &w, Expect::Any, "other").unwrap();
                }
            });
            let new = NewItem {
                kind: Kind::Todo,
                title: "create".into(),
                workflow: (!config).then(|| "simple".into()),
                ..Default::default()
            };
            assert!(
                create_item(&s, &index, new, "create")
                    .unwrap_err()
                    .is_stale()
            );
            assert!(Index::build(&s).unwrap().entries().is_empty());
        }
    }

    fn slot(key: &str, n: u128) -> Slot {
        (key.parse().unwrap(), ItemId::from_parts(0, n))
    }

    #[test]
    fn finite_key_intervals_choose_the_only_available_slot() {
        let left = slot("A", 5);
        let id = ItemId::from_parts(0, 3);
        let right = slot("A0", 2);
        assert!(
            matches!(gap(id,Some(&left),Some(&right)),Err(OpError::Invalid(p)) if p[0].key == "position")
        );
        let right = slot("A00", 2);
        assert_eq!(gap(id, Some(&left), Some(&right)).unwrap().as_str(), "A0");
        let right = slot("00", 2);
        assert_eq!(gap(id, None, Some(&right)).unwrap().as_str(), "0");
    }

    #[test]
    fn full_sized_move_uses_the_boundary_only_if_the_id_fits() {
        for can_share in [true, false] {
            let (_dir, s) = setup();
            let a = add(&s, None);
            let b = add(&s, None);
            let (moving, anchor) = if can_share {
                (a.max(b), a.min(b))
            } else {
                (a.min(b), a.max(b))
            };
            let set_key = |id, key: &str, fill| {
                let (mut item, hash) = load_item(&s, &id).unwrap();
                item.position = key.parse().unwrap();
                if fill {
                    item.body = "x".into();
                    let extra = MAX_DOC_BYTES as usize - item.to_bytes().len();
                    item.body.push_str(&"x".repeat(extra));
                    assert_eq!(item.to_bytes().len() as u64, MAX_DOC_BYTES);
                }
                s.write(
                    &DocPath::item(&id),
                    &item.to_bytes(),
                    Expect::Hash(hash),
                    "fixture",
                )
                .unwrap()
                .hash
                .unwrap()
            };
            let anchor_hash = set_key(anchor, "z", false);
            let hash = set_key(moving, "U", true);
            let log = s.read(&DocPath::events(&moving)).unwrap();
            let head = s.plan_head().unwrap();
            let result = move_item(
                &s,
                &Index::build(&s).unwrap(),
                &moving,
                Placement::After(anchor),
                Expect::Hash(hash),
                "move",
            );
            if can_share {
                result.unwrap();
                let live = Index::build(&s).unwrap();
                assert_eq!(live.roots(), &[anchor, moving]);
                assert_eq!(live.get(&moving).unwrap().position.as_str(), "z");
                assert_eq!(
                    s.read(&DocPath::item(&moving)).unwrap().unwrap().0.len() as u64,
                    MAX_DOC_BYTES
                );
            } else {
                assert!(matches!(
                    result,
                    Err(OpError::Store(StoreError::TooLarge { .. }))
                ));
                assert_eq!(s.plan_head().unwrap(), head);
                assert_eq!(load_item(&s, &moving).unwrap().1, hash);
            }
            assert_eq!(load_item(&s, &anchor).unwrap().1, anchor_hash);
            assert_eq!(s.read(&DocPath::events(&moving)).unwrap(), log);
        }
    }

    #[test]
    fn create_after_a_long_external_anchor() {
        let (_dir, s) = setup();
        let anchor = add(&s, None);
        let (mut item, hash) = load_item(&s, &anchor).unwrap();
        item.position = "z".repeat(200_000).parse().unwrap();
        let bytes = item.to_bytes();
        s.write(
            &DocPath::item(&anchor),
            &bytes,
            Expect::Hash(hash),
            "fixture",
        )
        .unwrap();
        let new = NewItem {
            title: "after long anchor".into(),
            place: Placement::After(anchor),
            ..Default::default()
        };
        let (id, _) = create_item(&s, &Index::build(&s).unwrap(), new, "create").unwrap();
        assert_eq!(Index::build(&s).unwrap().roots(), &[anchor, id]);
        assert_eq!(s.read(&DocPath::item(&anchor)).unwrap().unwrap().0, bytes);
    }

    #[test]
    fn reparent_assigns_size_limited_children_as_a_group() {
        for feasible in [true, false] {
            let (_dir, s) = setup();
            let parent = add(&s, None);
            let root = add(&s, Some(parent));
            let mut ids = std::array::from_fn::<_, 4, _>(|_| add(&s, Some(parent)));
            ids.sort();
            let [right, second, low, high] = ids;
            let (left, first) = if feasible { (low, high) } else { (high, low) };
            for (id, p, key, full) in [
                (left, parent, "A", false),
                (root, parent, "B", false),
                (right, parent, "C", false),
                (first, root, "A", true),
                (second, root, "C", true),
            ] {
                let (mut item, hash) = load_item(&s, &id).unwrap();
                item.parent = Some(p);
                item.position = key.parse().unwrap();
                if full {
                    item.body = "x".into();
                    let extra = MAX_DOC_BYTES as usize - item.to_bytes().len();
                    item.body.push_str(&"x".repeat(extra));
                }
                s.write(
                    &DocPath::item(&id),
                    &item.to_bytes(),
                    Expect::Hash(hash),
                    "fixture",
                )
                .unwrap();
            }
            let index = Index::build(&s).unwrap();
            assert_eq!(index.children(&parent), &[left, root, right]);
            assert_eq!(index.children(&root), &[first, second]);
            let before = s.list().unwrap();
            let head = s.plan_head().unwrap();
            let histories =
                [first, second].map(|id| s.read(&DocPath::events(&id)).unwrap().unwrap().0);
            let result = delete_item(&s, &index, &root, DeleteMode::Reparent, "reparent");
            if !feasible {
                assert!(matches!(
                    result,
                    Err(OpError::Store(StoreError::TooLarge { .. }))
                ));
                assert_eq!(s.list().unwrap(), before);
                assert_eq!(s.plan_head().unwrap(), head);
                continue;
            }
            let changes = result.unwrap();
            assert_eq!(
                changes.iter().map(|c| c.path.clone()).collect::<Vec<_>>(),
                [first, second, root].map(|id| DocPath::item(&id))
            );
            let live = Index::build(&s).unwrap();
            assert_eq!(live.children(&parent), &[left, first, second, right]);
            for (id, key, history) in [(first, "A", &histories[0]), (second, "B", &histories[1])] {
                let (item, _) = load_item(&s, &id).unwrap();
                assert_eq!(item.parent, Some(parent));
                assert_eq!(item.position.as_str(), key);
                assert_eq!(item.to_bytes().len() as u64, MAX_DOC_BYTES);
                let log = s.read(&DocPath::events(&id)).unwrap().unwrap().0;
                let appended = log.strip_prefix(history.as_slice()).unwrap();
                let events = crate::events::parse(appended);
                assert_eq!(events.len(), 1);
                assert!(matches!(events[0].kind,EventKind::Moved{parent:p} if p==Some(parent)));
            }
            assert!(s.read(&DocPath::item(&root)).unwrap().is_none());
            assert!(s.read(&DocPath::events(&root)).unwrap().is_none());
            for id in [left, right, parent] {
                assert_eq!(index.get(&id).unwrap().hash, live.get(&id).unwrap().hash);
            }
            assert_eq!(s.plan_head().unwrap(), head + 6);
        }
    }

    #[test]
    fn bounded_key_can_shorten_an_interior_key_when_neither_neighbour_fits() {
        let window = PositionWindow {
            left: Some(slot("9zz", 5)),
            right: Some(slot("A00", 2)),
        };
        assert_eq!(
            window
                .least_key(ItemId::from_parts(0, 3), 1)
                .unwrap()
                .as_str(),
            "A"
        );
    }

    #[test]
    fn least_slot_prefers_an_interior_key_to_a_legal_upper_tie() {
        let window = PositionWindow {
            left: Some(slot("A", 5)),
            right: Some(slot("C", 4)),
        };
        let id = ItemId::from_parts(0, 3);
        assert_eq!(window.least_key(id, 1).unwrap().as_str(), "B");
        assert_eq!(window.least_key(id, 2).unwrap().as_str(), "A0");
    }

    #[test]
    fn reparent_gap_has_room_for_children_in_descending_id_order() {
        let mut left = slot("A", 60);
        let right = slot("B00", 1);
        for n in (2..60).rev() {
            let id = ItemId::from_parts(0, n);
            let next = (gap(id, Some(&left), Some(&right)).unwrap(), id);
            assert!(left < next && next < right);
            left = next;
        }
    }
}
