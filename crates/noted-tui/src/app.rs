//! `State`, `Msg`, `Effect`, the pure `update`, `view` and the event loop.
//!
//! How a message travels through [`update`]:
//!
//! 1. `update` applies what concerns the whole program (`Resize`, `Tick`, `Reloaded`, the sync
//!    indicator, `Go`, `OpenItem`, `Back`, `Quit`).
//! 2. A `Msg::Key` goes to the open prompt, if there is one. Else it goes to the `handle` of
//!    the current view; when that returns `None`, the global keys of [`crate::keymap`] apply.
//! 3. A `Msg::PromptDone` goes to the `handle` of the view that opened the prompt.
//! 4. Every other message goes to the `handle` of every view, current or not, in the order of
//!    [`ViewId::ALL`].
//! 5. `Effect::Msg` values in the result are fed back into `update` before it returns.

// Stub of WP-00: WP-20 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::sync::Arc;

use crossterm::event::KeyEvent;
use noted_core::ops::{DeleteMode, ItemPatch, NewItem, NewResource, Placement, StagesEdit};
use noted_core::{Change, Expect, Hash, Index, Item, ItemId, StageStatus, Store, Workflow};
use noted_sync::{ParkedContent, SyncReport, SyncStatus};
use ratatui::Frame;

use crate::theme::Theme;
use crate::views;
use crate::widgets::prompt::{Answer, Prompt};
use crate::worker::Job;

/// What `noted tui` passes to [`run`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TuiOptions {
    /// Draw with ASCII characters only (already resolved: flag, then `ui.ascii`).
    pub ascii: bool,
    /// The actor name of every change made here.
    pub actor: String,
    /// Never sync by itself, whatever `remote.auto_sync` says.
    pub no_auto_sync: bool,
}

/// The views of §9.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ViewId {
    /// The item tree with the preview.
    #[default]
    Tree,
    /// The todo table.
    Todos,
    /// One item.
    Item,
    /// Search.
    Search,
    /// Sync state and parked conflicts.
    Sync,
    /// The key list.
    Help,
}

impl ViewId {
    /// Every view, in the order in which `update` offers messages to them.
    pub const ALL: [ViewId; 6] = [
        ViewId::Tree,
        ViewId::Todos,
        ViewId::Item,
        ViewId::Search,
        ViewId::Sync,
        ViewId::Help,
    ];
}

/// The whole state of the TUI.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// What every view reads.
    pub shared: Shared,
    /// The view that is drawn and gets the keys.
    pub view: ViewId,
    /// The views to return to with `Esc`, the newest last.
    pub back: Vec<ViewId>,
    /// The open prompt; it gets every key while it is open.
    pub prompt: Option<Prompt>,
    /// Set by `Msg::Quit`; the event loop ends.
    pub quit: bool,
    /// State of the Tree view.
    pub tree: views::tree::TreeState,
    /// State of the Todos view.
    pub todos: views::todos::TodosState,
    /// State of the Item view.
    pub item: views::item::ItemState,
    /// State of the Search view.
    pub search: views::search::SearchState,
    /// State of the Sync view.
    pub sync: views::sync::SyncState,
    /// State of the Help view.
    pub help: views::help::HelpState,
}

/// The part of the state that belongs to no view. Views read it; they write only `message`.
#[derive(Debug, Clone, Default)]
pub struct Shared {
    /// The name of the store, for the status line.
    pub store_name: String,
    /// The index at `seq`.
    pub index: Arc<Index>,
    /// The workflows of the store with their slugs, in slug order.
    pub workflows: Vec<(String, Workflow)>,
    /// The store's `todo.default_workflow`.
    pub default_workflow: String,
    /// The sequence number of the newest change in `index`.
    pub seq: u64,
    /// The actor name of every change made here.
    pub actor: String,
    /// Glyphs and styles.
    pub theme: Theme,
    /// Width and height of the terminal.
    pub size: (u16, u16),
    /// The time of the last `Msg::Tick`; `update` never reads a clock.
    pub now: jiff::Timestamp,
    /// The sync part of the status line.
    pub sync: SyncIndicator,
    /// The last message, for the status line.
    pub message: Option<Message>,
}

/// The sync state shown in the status line (§9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncIndicator {
    /// The store has no remote: nothing is shown and the Sync view says so.
    #[default]
    NoRemote,
    /// `synced`
    Synced,
    /// `3 pending`
    Pending(usize),
    /// `syncing…`
    Syncing,
    /// `offline`: the last sync did not reach the server.
    Offline,
    /// `2 conflicts`
    Conflicts(usize),
}

/// A line for the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The text, one line.
    pub text: String,
    /// Whether it reports a failure.
    pub error: bool,
}

impl Message {
    /// A message that reports something that worked.
    pub fn info(text: impl Into<String>) -> Message {
        Message {
            text: text.into(),
            error: false,
        }
    }

    /// A message that reports a failure.
    pub fn error(text: impl Into<String>) -> Message {
        Message {
            text: text.into(),
            error: true,
        }
    }
}

/// A new picture of the store, made by `Effect::Reload` and after every store change.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// The name of the store.
    pub store_name: String,
    /// The index.
    pub index: Arc<Index>,
    /// The workflows with their slugs, in slug order.
    pub workflows: Vec<(String, Workflow)>,
    /// The store's `todo.default_workflow`.
    pub default_workflow: String,
    /// The sequence number of the newest change.
    pub seq: u64,
}

impl PartialEq for Snapshot {
    /// Two snapshots are equal when they share the index and agree elsewhere.
    fn eq(&self, other: &Snapshot) -> bool {
        Arc::ptr_eq(&self.index, &other.index)
            && self.seq == other.seq
            && self.store_name == other.store_name
            && self.default_workflow == other.default_workflow
            && self.workflows == other.workflows
    }
}

/// One item read from the store: the answer to `Effect::LoadItem`.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemLoaded {
    /// The item that was asked for.
    pub id: ItemId,
    /// The item, or why it cannot be shown (deleted meanwhile, does not parse).
    pub result: Result<ItemDetail, String>,
}

/// An item with what the index does not hold.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemDetail {
    /// The item.
    pub item: Item,
    /// The hash of its file: the `expect` of an op on it.
    pub hash: Hash,
    /// The archive blobs of its resources whose bytes are in the local store.
    pub local_blobs: Vec<Hash>,
}

/// A mutation, one variant per function of `noted_core::ops` that the TUI uses (D20).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpRequest {
    /// `ops::create_item`
    Create(NewItem),
    /// `ops::update_item`
    Update {
        /// The item.
        id: ItemId,
        /// The new values.
        patch: ItemPatch,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::move_item`
    Move {
        /// The item.
        id: ItemId,
        /// Where it goes.
        to: Placement,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::delete_item`
    Delete {
        /// The item.
        id: ItemId,
        /// What happens to the children.
        mode: DeleteMode,
    },
    /// `ops::set_stage`
    SetStage {
        /// The item.
        id: ItemId,
        /// The stage id.
        stage: String,
        /// The new status.
        status: StageStatus,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::edit_stages`
    EditStages {
        /// The item.
        id: ItemId,
        /// The change to the stage list.
        edit: StagesEdit,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::set_cancelled`
    SetCancelled {
        /// The item.
        id: ItemId,
        /// Cancel (`true`) or reopen.
        cancelled: bool,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::add_resource`
    AddResource {
        /// The item.
        id: ItemId,
        /// The link.
        new: NewResource,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::remove_resource`
    RemoveResource {
        /// The item.
        id: ItemId,
        /// The resource id.
        resource: String,
        /// The hash the view last saw.
        expect: Expect,
    },
}

/// The answer to `Effect::Op`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpDone {
    /// The view that asked.
    pub owner: ViewId,
    /// What was asked.
    pub request: OpRequest,
    /// What came of it.
    pub result: Result<OpOk, OpFailed>,
}

/// An op that was carried out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OpOk {
    /// The id of the item that `Create` made.
    pub created: Option<ItemId>,
    /// The id of the resource that `AddResource` made.
    pub resource: Option<String>,
    /// The changes to item files.
    pub changes: Vec<Change>,
}

/// An op that changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpFailed {
    /// The item changed since the view read it (`OpError::is_stale`): reload and say so.
    pub stale: bool,
    /// The error as text, for the status line.
    pub message: String,
}

/// A failure of the worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobFailed {
    /// The server was not reached (`RemoteError::Transport`): the status line shows `offline`.
    pub offline: bool,
    /// The error as text.
    pub message: String,
}

/// What a parked conflict can be asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConflictAction {
    /// Read both versions, to show them.
    Show,
    /// Write the parked version back as a new local edit.
    Restore,
    /// Remove the parked version.
    Drop,
}

/// Everything that can happen.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// A key press.
    Key(KeyEvent),
    /// The terminal has a new size.
    Resize {
        /// Columns.
        width: u16,
        /// Rows.
        height: u16,
    },
    /// Sent once a second with the current time.
    Tick(jiff::Timestamp),
    /// The store changed, or `Effect::Reload` was carried out.
    Reloaded(Box<Snapshot>),
    /// The answer to `Effect::LoadItem`.
    ItemLoaded(Box<ItemLoaded>),
    /// The answer to `Effect::Op`.
    OpDone(Box<OpDone>),
    /// The editor of `Effect::Edit` ended; `Err` holds why the file was not accepted.
    Edited {
        /// The item.
        id: ItemId,
        /// Whether the edited file was valid and saved.
        result: Result<(), String>,
    },
    /// The prompt was answered or cancelled. Sent to the view that opened it.
    PromptDone {
        /// The view that opened the prompt.
        owner: ViewId,
        /// The tag that view gave the prompt.
        tag: &'static str,
        /// The answer.
        answer: Answer,
    },
    /// Switch to a view; the current one is remembered for `Back`.
    Go(ViewId),
    /// Show an item in the Item view.
    OpenItem(ItemId),
    /// Return to the view before this one.
    Back,
    /// A sync began (asked for by a key or by auto-sync).
    SyncStarted,
    /// The answer to `Job::Sync`.
    SyncDone(Box<Result<SyncReport, JobFailed>>),
    /// The answer to `Job::Status`.
    SyncStatus(Box<Result<SyncStatus, JobFailed>>),
    /// The answer to `Job::Conflict`.
    ConflictDone {
        /// The id of the parked conflict.
        id: String,
        /// What was asked.
        action: ConflictAction,
        /// For `Show` both versions, else `None`.
        result: Result<Option<Box<ParkedContent>>, JobFailed>,
    },
    /// The answer to `Job::Archive`; `Ok` holds warnings of the archiver.
    ArchiveDone {
        /// The item.
        id: ItemId,
        /// The resource id.
        resource: String,
        /// The warnings, or why nothing was archived.
        result: Result<Vec<String>, JobFailed>,
    },
    /// End the program.
    Quit,
}

/// What `update` asks the event loop to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Feed this message into `update`. `update` does that itself before it returns; the
    /// event loop never sees this variant.
    Msg(Box<Msg>),
    /// Build a new [`Snapshot`]; answered with `Msg::Reloaded`.
    Reload,
    /// Read an item; answered with `Msg::ItemLoaded`.
    LoadItem(ItemId),
    /// Carry out a mutation; answered with `Msg::OpDone`. The store change that follows
    /// arrives as `Msg::Reloaded`.
    Op {
        /// The view that asks; it is named in the answer.
        owner: ViewId,
        /// The mutation.
        request: Box<OpRequest>,
    },
    /// Suspend the TUI and open the item file in `$VISUAL`, `$EDITOR` or `vi`; answered with
    /// `Msg::Edited`.
    Edit(ItemId),
    /// Open a URL with the system's handler.
    OpenUrl(String),
    /// Open the bytes of a local blob with the system's handler.
    OpenBlob(Hash),
    /// Put text on the clipboard with OSC 52.
    Copy(String),
    /// Give work to the worker thread; answered with the message the [`Job`] names.
    Job(Job),
}

/// Changes the state for one message and says what has to be done. Pure: it reads no clock,
/// no file and no terminal.
pub fn update(state: &mut State, msg: Msg) -> Vec<Effect> {
    todo!()
}

/// Draws the current view, the status line and the open prompt.
pub fn view(state: &State, frame: &mut Frame) {
    todo!()
}

/// Opens the terminal and runs the event loop until the user quits. The terminal is restored
/// on exit, on panic and on Ctrl-C.
pub fn run(store: Store, opts: TuiOptions) -> anyhow::Result<()> {
    todo!()
}

impl State {
    /// The first state for a store: the snapshot, the options, every view in its default.
    pub fn new(snapshot: Snapshot, opts: &TuiOptions, has_remote: bool) -> State {
        todo!()
    }
}

/// Reads a [`Snapshot`] from the store.
pub fn snapshot(store: &Store) -> anyhow::Result<Snapshot> {
    todo!()
}

/// Carries out an effect that needs only the store (`Reload`, `LoadItem`, `Op`) and returns
/// its answer; `None` for every other effect. Used by the event loop and by tests.
pub fn perform(store: &Store, actor: &str, effect: &Effect) -> Option<Msg> {
    todo!()
}

/// Test helper: feeds the messages into `update` one by one, carries out the store effects
/// with [`perform`] (and a reload after each op) until none is left, and returns the other
/// effects in order.
pub fn drive(state: &mut State, store: &Store, msgs: impl IntoIterator<Item = Msg>) -> Vec<Effect> {
    todo!()
}

/// Test helper: the frame that [`view`] draws at the given size, as text with one line per
/// row and trailing spaces removed.
pub fn render_to_string(state: &State, width: u16, height: u16) -> String {
    todo!()
}
