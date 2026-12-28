//! `State`, `Msg`, `Effect`, the pure `update`, `view` and the event loop.
//!
//! How a message travels through [`update`]:
//!
//! 1. `update` applies what concerns the whole program (`Resize`, `Tick`, `Reloaded`, the sync
//!    indicator, `Go`, `OpenItem`, `Back`, `Quit`).
//! 2. A `Msg::Key` goes to the open prompt, if there is one. Else it goes to the `handle` of
//!    the current view; outside Editor, when that returns `None`, the global keys of [`crate::keymap`] apply.
//! 3. A `Msg::PromptDone` goes to the `handle` of the view that opened the prompt.
//! 4. Every other message goes to the `handle` of every view, current or not, in the order of
//!    [`ViewId::ALL`].
//! 5. `Effect::Msg` values in the result are fed back into `update` before it returns.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::keymap::Binding;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use noted_core::ops::{self, CardSlot, OpError, StageKey, WorkflowEdit};
use noted_core::ops::{DeleteMode, ItemPatch, NewItem, NewResource, Placement, StagesEdit};
use noted_core::ops::{NewRepository, RepositoryPatch, ResourcePatch};
use noted_core::repository::RepoInput;
use noted_core::{Change, Expect, Hash, Index, Item, ItemId, StageStatus, Store, Workflow};
use noted_core::{config::StoreConfig, label::LabelDef};
use noted_sync::{ParkedContent, SyncReport, SyncStatus};
use ratatui::Frame;
use ratatui::Terminal;
use ratatui::backend::{CrosstermBackend, TestBackend};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::keymap::{self, Action};
use crate::theme::Theme;
use crate::views;
use crate::widgets::{
    command,
    prompt::{Answer, Prompt},
};
use crate::worker::Job;
use crate::{
    term,
    widgets::prompt,
    worker::{StoreIo, StoreJobs, Worker},
};

/// What `noted tui` passes to [`run`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TuiOptions {
    /// Enable vim editor keys.
    pub vim: bool,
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
    /// The items: tree, todos and search in one list, with the filter line and the preview.
    #[default]
    Items,
    /// The board view.
    Board,
    /// One item.
    Item,
    /// Body editor.
    Editor,
    /// The workflows view.
    Workflows,
    /// Sync state and parked conflicts.
    Sync,
    /// The key list.
    Help,
}

impl ViewId {
    /// Every view, in the order in which `update` offers messages to them.
    pub const ALL: [ViewId; 7] = [
        ViewId::Items,
        ViewId::Board,
        ViewId::Item,
        ViewId::Editor,
        ViewId::Workflows,
        ViewId::Sync,
        ViewId::Help,
    ];
}

/// The layout class of the terminal (D39): a pure function of its size, see [`size_class`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeClass {
    /// Under [`WIDE_COLS`] columns or under [`WIDE_ROWS`] rows: the layouts of v1.2.
    Compact,
    /// From 120 columns and 28 rows.
    Wide,
    /// From [`EXTRA_COLS`] columns (and 28 rows): the wide panels with other ratios.
    Extra,
}

/// The least number of columns of a wide terminal.
pub const WIDE_COLS: u16 = 120;
/// The least number of rows of a wide terminal.
pub const WIDE_ROWS: u16 = 28;
/// The least number of columns of an extra wide terminal.
pub const EXTRA_COLS: u16 = 180;

/// The class of a terminal of `size` (columns, rows).
pub fn size_class(size: (u16, u16)) -> SizeClass {
    let (columns, rows) = size;
    if columns < WIDE_COLS || rows < WIDE_ROWS {
        SizeClass::Compact
    } else if columns >= EXTRA_COLS {
        SizeClass::Extra
    } else {
        SizeClass::Wide
    }
}

/// A Back destination, including the selected row when leaving an item.
#[derive(Debug, Clone)]
pub struct Destination {
    /// The view to restore.
    pub view: ViewId,
    item: Option<views::item::ItemLocation>,
}

/// The whole state of the TUI.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub(crate) preview: Option<crate::widgets::archive::Preview>,
    open_request: u64,
    fetches: usize,
    spinner: usize,
    pending_blob: Option<Hash>,
    pending_file: Option<u64>,
    git_issued: u64,
    /// The git job that runs, if any; there is one at a time.
    pub(crate) git: Option<crate::gitjob::Running>,
    /// What every view reads.
    pub shared: Shared,
    /// The view that is drawn and gets the keys.
    pub view: ViewId,
    /// The views to return to with `Esc`, the newest last.
    pub back: Vec<Destination>,
    /// The open prompt; it gets every key while it is open.
    pub prompt: Option<Prompt>,
    /// Set by `Msg::Quit`; the event loop ends.
    pub quit: bool,
    /// State of the Board view.
    pub board: views::board::BoardState,
    /// State of the Workflows view.
    pub workflows: views::workflows::WorkflowsState,
    /// State of the Items view.
    pub items: views::items::ItemsState,
    /// State of the Item view.
    pub item: views::item::ItemState,
    /// State of the body editor.
    pub editor: views::editor::EditorState,
    /// State of the Sync view.
    pub sync: views::sync::SyncState,
    /// State of the Help view.
    pub help: views::help::HelpState,
}

/// The part of the state that belongs to no view. Views read it; they write only `message`.
#[derive(Debug, Clone)]
pub struct Shared {
    /// Whether the editor uses vim keys.
    pub vim: bool,
    /// Use real-time highlighting deadlines.
    pub timed: bool,
    /// Configuration observed with the snapshot.
    pub config: StoreConfig,
    /// Hash of the observed configuration bytes.
    pub config_hash: Hash,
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
    /// The names under `.noted/repos` at `seq`: which repositories have a clone on this device.
    pub clone_dirs: std::collections::BTreeSet<String>,
    /// The absolute path of `.noted/repos`; empty before the first snapshot.
    pub repos_dir: std::path::PathBuf,
    /// The actor name of every change made here.
    pub actor: String,
    /// Glyphs and styles.
    pub theme: Theme,
    /// Width and height of the terminal.
    pub size: (u16, u16),
    /// The time of the last `Msg::Tick`; `update` never reads a clock.
    pub now: jiff::Timestamp,
    /// Civil time zone for displayed dates.
    pub zone: jiff::tz::TimeZone,
    /// The sync part of the status line.
    pub sync: SyncIndicator,
    /// Automatic sync cadence for the Sync view; `None` still permits manual sync.
    pub auto_sync_interval: Option<Duration>,
    /// The last message, for the status line.
    pub message: Option<Message>,
}

/// The sync state shown in the status line (§9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncIndicator {
    /// The store has no remote: nothing is shown and the Sync view says so.
    #[default]
    NoRemote,
    /// There is a remote, but its local sync status has not been read yet.
    Unknown,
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
    display: MessageDisplay,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MessageDisplay {
    Normal,
    Notice,
    DraftPath,
    ArchiveExport,
    // Keep the current error (e.g. a draft path) alongside only the latest export result.
    ErrorWithExport(String),
}

impl Message {
    /// A message that reports something that worked.
    pub fn info(text: impl Into<String>) -> Message {
        Message {
            text: text.into(),
            error: false,
            display: MessageDisplay::Normal,
        }
    }

    /// An informational message that does not report a completed action.
    pub fn notice(text: impl Into<String>) -> Message {
        Message {
            display: MessageDisplay::Notice,
            ..Message::info(text)
        }
    }

    /// A message that reports a failure.
    pub fn error(text: impl Into<String>) -> Message {
        Message {
            text: text.into(),
            error: true,
            display: MessageDisplay::Normal,
        }
    }
}

/// A new picture of the store, made by `Effect::Reload` and after every store change.
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// Configuration observed with the snapshot.
    pub config: StoreConfig,
    /// Hash of the observed configuration bytes.
    pub config_hash: Hash,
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
    /// The names under `STORE/.noted/repos` (M12: `repository::clone_dirs`, one `readdir` made
    /// with the snapshot; no process runs).
    pub clone_dirs: std::collections::BTreeSet<String>,
    /// The absolute path of `STORE/.noted/repos`, which `p` joins with a clone's name.
    pub repos_dir: std::path::PathBuf,
}

impl PartialEq for Snapshot {
    /// Two snapshots are equal when they share the index and agree elsewhere.
    fn eq(&self, other: &Snapshot) -> bool {
        Arc::ptr_eq(&self.index, &other.index)
            && self.config == other.config
            && self.config_hash == other.config_hash
            && self.seq == other.seq
            && self.store_name == other.store_name
            && self.default_workflow == other.default_workflow
            && self.workflows == other.workflows
            && self.clone_dirs == other.clone_dirs
            && self.repos_dir == other.repos_dir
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
    /// What the store holds of the file resources of the item, one entry for each.
    pub files: Vec<FileState>,
}

/// What the local store holds of one file resource: its description and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileState {
    /// The blob of the file.
    pub blob: Hash,
    /// The stored type and size, `None` while the description is missing or unreadable.
    pub description: Option<(String, u64)>,
    /// The name stored with the description, if it has one.
    pub file_name: Option<String>,
    /// Whether the bytes are in the local store.
    pub here: bool,
}

/// The index used to present a tree action. Retain it when opening a prompt.
#[derive(Debug, Clone)]
pub struct ObservedIndex(pub Arc<Index>);

impl PartialEq for ObservedIndex {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ObservedIndex {}

/// A mutation, one variant per function of `noted_core::ops` that the TUI uses (D20).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpRequest {
    SetLabels {
        id: ItemId,
        add: Vec<String>,
        remove: Vec<String>,
        expect: Expect,
    },
    MoveCard {
        observed: ObservedIndex,
        seq: u64,
        id: ItemId,
        column: Option<String>,
        slot: CardSlot,
        expect: Expect,
        config: Hash,
    },
    SetColumns {
        columns: Vec<String>,
        expect: Expect,
    },
    DefineLabel {
        name: String,
        def: LabelDef,
        expect: Expect,
    },
    BoardInit {
        config: Hash,
    },
    SetResourceNote {
        id: ItemId,
        resource: String,
        note: Option<String>,
        expect: Expect,
    },
    EditWorkflow {
        slug: String,
        edit: WorkflowEdit,
        expect: Expect,
    },
    /// `ops::create_item`
    Create(ObservedIndex, NewItem),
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
        /// The tree against which the placement was chosen.
        observed: ObservedIndex,
        /// The item.
        id: ItemId,
        /// Where it goes.
        to: Placement,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::delete_item`
    Delete {
        /// The tree presented for confirmation, including the subtree's hashes.
        observed: ObservedIndex,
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
    /// `ops::import_file`, then `ops::attach_file`; carried out by `Job::AttachFile`.
    AttachFile {
        /// The item.
        id: ItemId,
        /// The path as typed, untouched.
        path: String,
        /// The title; `None` names the resource by the file's name.
        title: Option<String>,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::edit_resource`
    EditResource {
        /// The item.
        id: ItemId,
        /// The resource id.
        resource: String,
        /// The values that change.
        patch: ResourcePatch,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::add_repository`
    AddRepository {
        /// The item.
        id: ItemId,
        /// The address and the branch or tag, as `RepoInput::parse` gave them.
        input: RepoInput,
        /// The title; `None` has none.
        title: Option<String>,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::edit_repository`
    EditRepository {
        /// The item.
        id: ItemId,
        /// The resource id.
        resource: String,
        /// The values that change.
        patch: RepositoryPatch,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// `ops::rename_label`
    RenameLabel {
        /// The old name.
        from: String,
        /// The new name.
        to: String,
        /// The `noted.toml` hash as drawn.
        config: Hash,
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

/// A failed op; an I/O failure can occur after the document was committed.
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
    OpenText {
        target: Box<TextTarget>,
        hash: Hash,
    },
    WorkflowLoaded(Box<WorkflowLoaded>),
    /// Completion of one requested archive preview, including retrieval failures.
    BlobOpened {
        /// The open request this result answers.
        request: u64,
        /// Inert preview text, or why the archive could not be opened.
        result: Result<String, String>,
    },
    /// Outcome of an explicitly requested archive export.
    BlobSaved(Result<(), String>),
    /// Open the body editor on the selected revision.
    OpenEditor(ItemId, Hash),
    /// Refresh the rendered Markdown after a pause in editor input.
    RefreshEditorPreview,
    /// A bracketed paste, kept as one event.
    Paste(String),
    /// The path of the saved body draft or its write error.
    DraftWritten(Result<std::path::PathBuf, String>),
    /// A key press.
    Key(KeyEvent),
    /// The terminal has a new size.
    Resize {
        /// Columns.
        width: u16,
        /// Rows.
        height: u16,
    },
    /// Clock for sync scheduling and the 120 ms busy animation.
    Tick(jiff::Timestamp),
    /// The store changed, or `Effect::Reload` was carried out.
    Reloaded(Box<Snapshot>),
    /// A local effect failed; leave the UI usable and display the error.
    Failed(String),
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
    /// A cleaned progress line of the git job with this id.
    GitProgress(u64, String),
    /// The answer of the git job with this id.
    GitDone(u64, crate::gitjob::GitAnswer),
    /// End the program.
    Quit,
}

/// What `update` asks the event loop to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    LoadWorkflow(String),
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
    /// Edit a temporary full-file draft in `$VISUAL`, `$EDITOR` or `vi`, conditioned on
    /// the observed hash; answered with `Msg::Edited`.
    Edit(ItemId, Hash),
    /// Save a private recovery copy outside the synced documents.
    WriteDraft(String),
    /// Open a URL with the system's handler.
    OpenUrl(String),
    /// Request a verified terminal preview. `update` assigns the worker request id.
    OpenBlob(Hash),
    /// Open a file resource with the system's viewer. `update` assigns the request id and
    /// emits `Job::OpenFile`.
    OpenFile(Hash),
    /// Put text on the clipboard with OSC 52.
    Copy(String),
    /// Give work to the worker thread; answered with the message the [`Job`] names.
    Job(Job),
    /// Run a git job on the git worker; `update` assigns its id. Answered with
    /// `Msg::GitProgress` and `Msg::GitDone`.
    Git(Box<crate::gitjob::GitRequest>),
    /// Stop the git job with this id.
    CancelGit(u64),
}

/// Changes the state for one message and says what has to be done. Pure: it reads no clock,
/// no file and no terminal.
pub fn update(state: &mut State, msg: Msg) -> Vec<Effect> {
    let refresh_commands = !matches!(msg, Msg::Tick(_) | Msg::Key(_) | Msg::Paste(_));
    let effects = route_message(state, msg);
    if refresh_commands && let Some(mut commands) = state.prompt.take_if(|p| p.tag == "palette") {
        // Use the same view geometry the key will have once Commands closes (e.g. for PgDn).
        commands.refresh_commands(state);
        state.prompt = (state.view != ViewId::Editor).then_some(commands);
    }
    effects
}

fn route_message(state: &mut State, msg: Msg) -> Vec<Effect> {
    let mut effects = Vec::new();
    let mut editor_effects = 0..0;
    // Abandon only the presentation. A worker already verifying or repairing the cache
    // still finishes. A new OpenBlob effect below can establish a fresh intent.
    if matches!(&msg, Msg::Key(key) if key.kind != KeyEventKind::Release)
        || matches!(
            msg,
            Msg::Go(_)
                | Msg::OpenItem(_)
                | Msg::Back
                | Msg::Edited { .. }
                | Msg::Failed(_)
                | Msg::BlobSaved(Err(_))
                | Msg::Quit
        )
    {
        state.pending_blob = None;
    }
    match &msg {
        // A queued notification can predate the synchronous refresh after a local edit.
        Msg::Reloaded(s) if s.seq < state.shared.seq => return effects,
        Msg::Key(key) if key.kind == KeyEventKind::Release => return effects,
        Msg::Paste(text) => {
            if let Some(prompt) = state
                .preview
                .as_mut()
                .and_then(|p| p.destination.as_mut())
                .or(state.prompt.as_mut())
            {
                prompt.paste(text);
            } else if state.view == ViewId::Editor {
                effects = views::editor::handle(state, &msg).unwrap_or_default();
            } else if views::items::typing(state) {
                effects = views::items::handle(state, &msg).unwrap_or_default();
            }
        }
        Msg::Key(key) if state.preview.is_some() => {
            return crate::widgets::archive::key(state, *key);
        }
        Msg::Key(key) => {
            if key.code == KeyCode::Enter
                && state.prompt.as_ref().is_some_and(|p| p.tag == "palette")
            {
                let (width, height) = state.shared.size;
                let section = frame_parts(state, Rect::new(0, 0, width, height)).command;
                if !prompt::can_run_command(section) {
                    return effects;
                }
            }
            effects = if let Some(prompt) = &mut state.prompt {
                if let Some(answer) = prompt::handle_key(prompt, *key) {
                    if prompt.tag == "palette" && answer == Answer::Cancelled {
                        state.prompt = None;
                        return vec![];
                    }
                    let done = if let Some(key) = prompt.chosen_key(&answer) {
                        Msg::Key(key)
                    } else {
                        Msg::PromptDone {
                            owner: prompt.owner,
                            tag: prompt.tag,
                            answer,
                        }
                    };
                    state.prompt = None;
                    vec![Effect::Msg(Box::new(done))]
                } else {
                    vec![]
                }
            } else if state.view == ViewId::Editor {
                handle(state.view, state, &msg).unwrap_or_default()
            } else {
                handle(state.view, state, &msg).unwrap_or_else(|| global_key(state, *key))
            };
        }
        Msg::PromptDone { owner, .. } => effects = handle(*owner, state, &msg).unwrap_or_default(),
        _ => {
            match &msg {
                Msg::Resize { width, height } => {
                    state.shared.size = (*width, *height);
                    if let Some(preview) = &mut state.preview {
                        preview.resize(content_area(Rect::new(0, 0, *width, *height)).width);
                    }
                }
                Msg::Tick(now) => {
                    state.shared.now = *now;
                    if state.animating() {
                        state.spinner = state.spinner.wrapping_add(1);
                    }
                }
                Msg::OpenEditor(..) | Msg::OpenText { .. } => state.go(ViewId::Editor),
                Msg::ArchiveDone { .. } => state.fetches = state.fetches.saturating_sub(1),
                Msg::BlobOpened { request, result } => {
                    state.fetches = state.fetches.saturating_sub(1);
                    if state.pending_file == Some(*request) {
                        state.pending_file = None;
                        state.shared.message = Some(match result {
                            Ok(text) => Message::info(text),
                            Err(error) => Message::error(error),
                        });
                        return effects;
                    }
                    if *request != state.open_request {
                        return effects;
                    }
                    let Some(hash) = state.pending_blob.take() else {
                        return effects;
                    };
                    if state.prompt.is_some() || state.quit {
                        return effects;
                    }
                    match result {
                        Ok(text) => {
                            state.preview = Some(crate::widgets::archive::Preview::new(
                                hash,
                                text.clone(),
                                content_area(Rect::new(
                                    0,
                                    0,
                                    state.shared.size.0,
                                    state.shared.size.1,
                                ))
                                .width,
                            ));
                        }
                        Err(error) => state.shared.message = Some(Message::error(error)),
                    }
                }
                Msg::BlobSaved(result) => {
                    let mut outcome = match result {
                        Ok(()) => Message::info("saved"),
                        Err(err) => Message::error(err),
                    };
                    if let Some(current) = &mut state.shared.message
                        && current.error
                        && current.display != MessageDisplay::ArchiveExport
                    {
                        current.display = MessageDisplay::ErrorWithExport(outcome.text);
                    } else {
                        outcome.display = MessageDisplay::ArchiveExport;
                        state.shared.message = Some(outcome);
                    }
                }
                Msg::Reloaded(snapshot) => state.shared.reload(snapshot),
                Msg::GitProgress(id, line) => {
                    // An error from another action stays until the job's own answer, which always
                    // replaces the message; a progress line is not worth hiding a failure.
                    let shown_error = state.shared.message.as_ref().is_some_and(|m| m.error);
                    if let Some(job) = state
                        .git
                        .as_ref()
                        .filter(|j| j.id == *id && !j.stopping && !shown_error)
                    {
                        let text = format!("{}: {line}", job.progress_label());
                        state.shared.message = Some(Message::notice(views::item::printable(&text)));
                    }
                }
                Msg::GitDone(id, answer) => {
                    if let Some(job) = state.git.take_if(|j| j.id == *id) {
                        effects.extend(views::item::git_done(state, job, answer));
                    }
                }
                Msg::Failed(error) => state.shared.message = Some(Message::error(error)),
                Msg::DraftWritten(result) => {
                    state.shared.message = Some(match result {
                        Ok(path) => Message {
                            display: MessageDisplay::DraftPath,
                            ..Message::info(format!("draft retained at {}", path.display()))
                        },
                        Err(err) => Message::error(err),
                    });
                }
                Msg::Go(view) => state.go(*view),
                Msg::OpenItem(id) => {
                    state.remember();
                    state.view = ViewId::Item;
                    effects.push(Effect::LoadItem(*id));
                }
                Msg::Back => {
                    if let Some(destination) = state.back.pop() {
                        state.view = destination.view;
                        if let Some(item) = destination.item {
                            effects.push(state.item.restore(item));
                        }
                    }
                }
                Msg::Quit => state.quit = true,
                Msg::SyncStarted => state.shared.sync = SyncIndicator::Syncing,
                Msg::SyncDone(result) => match result.as_ref() {
                    Ok(report) => {
                        state.shared.sync = indicator(report.parked.len(), report.pending.len())
                    }
                    Err(err) => state.shared.sync_failed(err),
                },
                Msg::SyncStatus(result) => match result.as_ref() {
                    Ok(status) if status.remote.is_none() => {
                        state.shared.sync = SyncIndicator::NoRemote
                    }
                    Ok(status) => {
                        state.shared.sync = indicator(status.parked.len(), status.pending.len())
                    }
                    Err(err) => state.shared.sync_failed(err),
                },
                // The editor reports its own checked save errors; a reply can belong to
                // an opening that has already been dismissed.
                Msg::OpDone(done) if !views::editor::is_body_write(done) => {
                    if let Err(err) = &done.result {
                        state.shared.message = Some(Message::error(&err.message));
                    }
                }
                Msg::Edited {
                    result: Err(err), ..
                } => state.shared.message = Some(Message::error(err)),
                _ => (),
            }
            for id in ViewId::ALL {
                if let Some(more) = handle(id, state, &msg) {
                    if id == ViewId::Editor {
                        editor_effects = effects.len()..effects.len() + more.len();
                    }
                    effects.extend(more);
                }
            }
        }
    }
    let mut work = vec![];
    // Editor reads are issued on OpenEditor, OpenText and a stale OpDone above. Record every
    // LoadItem and LoadWorkflow in worker order, including reads interleaved through nested
    // Msg effects.
    let opening = state.editor.opening;
    for (index, effect) in effects.into_iter().enumerate() {
        state
            .editor
            .observe_read(&effect, editor_effects.contains(&index).then_some(opening));
        state
            .board
            .observe_effect(&effect, &mut state.shared.message);
        match effect {
            Effect::Msg(msg) => work.extend(update(state, *msg)),
            Effect::Job(Job::Archive { .. }) => {
                state.fetches += 1;
                work.push(effect);
            }
            Effect::OpenBlob(hash) => {
                state.fetches += 1;
                state.open_request = state.open_request.wrapping_add(1);
                state.pending_blob = Some(hash);
                work.push(Effect::Job(Job::OpenBlob {
                    request: state.open_request,
                    hash,
                }));
            }
            Effect::OpenFile(hash) => {
                state.fetches += 1;
                state.open_request = state.open_request.wrapping_add(1);
                state.pending_file = Some(state.open_request);
                work.push(Effect::Job(Job::OpenFile {
                    request: state.open_request,
                    hash,
                }));
            }
            Effect::Git(request) => {
                if state.git.is_none() {
                    state.git_issued = state.git_issued.wrapping_add(1);
                    let running = crate::gitjob::Running::new(state.git_issued, &request);
                    state.shared.message = Some(Message::notice(views::item::printable(
                        &running.progress_label(),
                    )));
                    state.git = Some(running);
                    work.push(Effect::Git(request));
                }
            }
            Effect::CancelGit(id) => {
                if let Some(job) = state.git.as_mut().filter(|j| j.id == id) {
                    job.stopping = true;
                    state.shared.message = Some(Message::notice("stopping git"));
                    work.push(Effect::CancelGit(id));
                }
            }
            other => work.push(other),
        }
    }
    work
}

fn indicator(conflicts: usize, pending: usize) -> SyncIndicator {
    if conflicts > 0 {
        SyncIndicator::Conflicts(conflicts)
    } else if pending > 0 {
        SyncIndicator::Pending(pending)
    } else {
        SyncIndicator::Synced
    }
}

fn global_key(state: &mut State, key: KeyEvent) -> Vec<Effect> {
    let msg = match keymap::global_action(key) {
        Some(Action::Back) => Msg::Back,
        Some(Action::Palette) => {
            state.prompt = Some(Prompt::commands(state));
            return vec![];
        }
        Some(Action::ViewBoard) => Msg::Go(ViewId::Board),
        Some(Action::ViewWorkflows) => Msg::Go(ViewId::Workflows),
        Some(action @ (Action::ViewItems | Action::ViewTodos | Action::ViewFilter)) => {
            let via = match action {
                Action::ViewItems => views::items::Via::Items,
                Action::ViewTodos => views::items::Via::Todos,
                _ => views::items::Via::Filter,
            };
            let mut effects = views::items::show(state, via);
            effects.push(Effect::Msg(Box::new(Msg::Go(ViewId::Items))));
            return effects;
        }
        Some(Action::ViewHelp) => Msg::Go(ViewId::Help),
        Some(Action::ViewSync) => Msg::Go(ViewId::Sync),
        Some(Action::Quit) => Msg::Quit,
        Some(Action::StopGit) => {
            return state
                .git
                .as_ref()
                .filter(|job| !job.stopping)
                .map(|job| vec![Effect::CancelGit(job.id)])
                .unwrap_or_default();
        }
        Some(Action::SyncNow) if state.shared.sync == SyncIndicator::NoRemote => {
            state.shared.message = Some(Message::notice("this store has no remote"));
            return vec![];
        }
        Some(Action::SyncNow) => return vec![Effect::Job(Job::Sync)],
        _ => return vec![],
    };
    vec![Effect::Msg(Box::new(msg))]
}

fn handle(id: ViewId, state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    let handler = match id {
        ViewId::Board => views::board::handle,
        ViewId::Workflows => views::workflows::handle,
        ViewId::Items => views::items::handle,
        ViewId::Item => views::item::handle,
        ViewId::Sync => views::sync::handle,
        ViewId::Help => views::help::handle,
        ViewId::Editor => views::editor::handle,
    };
    handler(state, msg)
}

/// Default readiness for view states whose renderer is still a placeholder.
pub trait Placeholder {
    /// Implemented views shadow this with an inherent `pub(crate) const READY: bool = true`.
    const READY: bool = false;
}
impl Placeholder for views::items::ItemsState {}
impl Placeholder for views::item::ItemState {}
impl Placeholder for views::sync::SyncState {}
impl Placeholder for views::help::HelpState {}

fn draw_body(state: &State, frame: &mut Frame, area: Rect) {
    let draw = match state.view {
        ViewId::Items if views::items::ItemsState::READY => views::items::draw,
        ViewId::Item if views::item::ItemState::READY => views::item::draw,
        ViewId::Sync if views::sync::SyncState::READY => views::sync::draw,
        ViewId::Board => views::board::draw,
        ViewId::Workflows => views::workflows::draw,
        ViewId::Editor => views::editor::draw,
        ViewId::Help if views::help::HelpState::READY => views::help::draw,
        _ => draw_placeholder,
    };
    draw(state, frame, area);
}

fn draw_placeholder(state: &State, frame: &mut Frame, area: Rect) {
    frame.render_widget(Paragraph::new(format!("{:?}", state.view)), area);
}

/// Draws the current view, the status line and the open prompt.
pub fn view(state: &State, frame: &mut Frame) {
    draw_frame(state, frame, draw_body);
}

pub(crate) struct FrameParts<'a> {
    pub(crate) body: Rect,
    messages: Rect,
    inline: Option<Line<'a>>,
    status: Rect,
    command: Rect,
    footer: Vec<Line<'a>>,
    pub(crate) details: Vec<Line<'a>>,
}

fn content_area(mut area: Rect) -> Rect {
    if area.width >= crate::widgets::panel::NARROW {
        area.x += 1;
        area.width -= 2;
    }
    area
}

/// Content dimensions for views that page through physical terminal rows.
pub fn body_area(state: &State) -> Rect {
    let (width, height) = state.shared.size;
    frame_parts(state, Rect::new(0, 0, width, height)).body
}

pub(crate) fn frame_parts(state: &State, area: Rect) -> FrameParts<'_> {
    let area = content_area(area);
    let theme = &state.shared.theme;
    let open = command::open_prompt(state).is_some();
    let mut prompt_height = if open {
        command::height(state, area.height)
    } else {
        0
    };
    let mut inline = None;
    let mut footer = vec![];
    let mut details = vec![];
    if let Some(msg) = &state.shared.message {
        let marker = if msg.error {
            Span::styled("! ", theme.error())
        } else if msg.display == MessageDisplay::Notice {
            Span::styled(if theme.ascii { "* " } else { "• " }, theme.dim())
        } else {
            Span::styled(
                if theme.ascii { "ok " } else { "✓ " },
                theme.status(noted_core::StageStatus::Done),
            )
        };
        let mut line = Line::from(marker);
        if let MessageDisplay::ErrorWithExport(outcome) = &msg.display {
            line.push_span(outcome.as_str());
            line.push_span(" | ");
        }
        line.push_span(msg.text.as_str());
        let (left, right) = status_parts(state, area.width);
        let fits =
            left.width() + line.width() + right.width() + if right.width() > 0 { 4 } else { 2 }
                <= usize::from(area.width);
        if fits && area.height >= 6 && !state.preview.as_ref().is_some_and(|p| p.reading_details())
        {
            inline = Some(line);
        } else {
            footer = crate::theme::wrap(&line, area.width);
        }
        if let Some(preview) = &state.preview
            && (preview.reading_details()
                || footer.len() > usize::from(area.height.saturating_sub(2)))
        {
            details = footer;
            footer = vec![if preview.reading_details() {
                Line::from("m / Esc: back to archive")
            } else if let MessageDisplay::ErrorWithExport(outcome) = &msg.display {
                Line::from(vec![Span::raw("m: details | "), Span::raw(outcome)])
            } else {
                Line::from("m: read error details")
            }];
        } else if state.preview.is_none() {
            // Reserve five view rows. With one notice row, keep the status line first,
            // then the hints; only the remaining rows may show more of the message.
            if !footer.is_empty() {
                // Leave room for both the notice and the status below the open composer.
                prompt_height = prompt_height.min(area.height.saturating_sub(7));
            }
            let spare = (area.height - prompt_height).saturating_sub(5);
            let limit = usize::from(spare.saturating_sub(2).max(1).min(spare));
            if footer.len() > limit {
                footer.truncate(limit);
                if let Some(row) = footer.last_mut()
                    && let Some(mut tail) = row.spans.pop()
                {
                    let width = usize::from(area.width).saturating_sub(row.width());
                    let marked = format!("{}{}", tail.content.trim_end(), theme.ellipsis());
                    tail.content = theme.truncate(&marked, width).into();
                    row.push_span(tail);
                }
            }
        }
    }
    let available = area.height - prompt_height;
    let message_height = u16::try_from(footer.len())
        .unwrap_or(u16::MAX)
        .min(available);
    let remaining = available - message_height;
    let status_height = u16::from(remaining >= 6 && (details.is_empty() || remaining > 6));
    let command_height = if open {
        prompt_height
    } else {
        u16::from(remaining >= 7 && details.is_empty())
    };
    let [body, messages, command, status] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(message_height),
        Constraint::Length(command_height),
        Constraint::Length(status_height),
    ])
    .areas(area);
    FrameParts {
        body,
        messages,
        command,
        status,
        footer,
        details,
        inline,
    }
}

fn status_parts(state: &State, width: u16) -> (Line<'static>, Line<'static>) {
    let theme = &state.shared.theme;
    let phase = if theme.ascii {
        ["|", "/", "-", "\\"]
    } else {
        ["⠋", "⠙", "⠹", "⠸"]
    };
    let sync = match state.shared.sync {
        SyncIndicator::Syncing => format!("{} syncing", phase[state.spinner % phase.len()]),
        _ if state.fetches > 0 => format!("{} fetching", phase[state.spinner % phase.len()]),
        SyncIndicator::Synced => format!("{} synced", if theme.ascii { "+" } else { "✓" }),
        SyncIndicator::Pending(n) => format!("{} {n} pending", if theme.ascii { "^" } else { "↑" }),
        SyncIndicator::Offline => format!("{} offline", if theme.ascii { "o" } else { "○" }),
        SyncIndicator::Conflicts(1) => "! 1 conflict".into(),
        SyncIndicator::Conflicts(n) => format!("! {n} conflicts"),
        SyncIndicator::NoRemote | SyncIndicator::Unknown => String::new(),
    };
    let right = Line::from(sync);
    let width = width.saturating_sub(right.width() as u16 + u16::from(right.width() > 0));
    let mut left = Line::from(Span::styled(
        "noted",
        theme.accent().add_modifier(ratatui::style::Modifier::BOLD),
    ));
    let name = format!("{:?}", state.view);
    let store_width = usize::from(width).saturating_sub(left.width() + name.len() + 4);
    if store_width > 1 && !state.shared.store_name.is_empty() {
        left.push_span(Span::styled(
            format!(
                "  {}",
                theme.truncate(&state.shared.store_name, store_width)
            ),
            theme.dim(),
        ));
    }
    left.push_span("  ");
    let location = match state.view {
        ViewId::Items => views::items::location(state),
        ViewId::Board => views::board::focused_column(state)
            .map_or(name, |column| format!("Board{}{column}", theme.separator())),
        ViewId::Item => state.item.title().map_or_else(
            || "Item".to_string(),
            |t| format!("Item{}{t}", theme.separator()),
        ),
        _ => name,
    };
    left.push_span(theme.truncate(&location, usize::from(width).saturating_sub(left.width())));
    (left, right)
}

fn draw_status(state: &State, frame: &mut Frame, area: Rect, inline: Option<Line<'_>>) {
    let (left, sync) = status_parts(state, area.width);
    let mut right = inline.unwrap_or_default();
    if right.width() > 0 && sync.width() > 0 {
        right.push_span("  ");
    }
    right.spans.extend(sync.spans);
    let width = area
        .width
        .saturating_sub(u16::try_from(right.width()).unwrap_or(u16::MAX));
    frame.render_widget(left, Rect { width, ..area });
    frame.render_widget(right.right_aligned(), area);
}

fn draw_frame(state: &State, frame: &mut Frame, body_view: fn(&State, &mut Frame, Rect)) {
    let parts = frame_parts(state, frame.area());
    draw_status(state, frame, parts.status, parts.inline);
    if let Some(preview) = &state.preview {
        preview.draw(frame, parts.body, &parts.details);
    } else {
        body_view(state, frame, parts.body);
    }
    frame.render_widget(Paragraph::new(parts.footer), parts.messages);
    command::draw(state, frame, parts.command);
}

/// How long the signal thread waits for a stopped `git` before it ends the process anyway.
#[cfg(unix)]
const GIT_STOP_WAIT: Duration = Duration::from_secs(10);

/// Opens the terminal and runs the event loop until the user quits. The terminal is restored
/// on exit, on panic and on Ctrl-C.
pub fn run(store: Store, opts: TuiOptions) -> anyhow::Result<()> {
    let local = noted_core::config::LocalConfig::load(store.dir())?;
    let changes = store.subscribe();
    let mut state = State::with_options(&opts, local.remote.is_some());
    state.shared.timed = true;
    state.shared.zone = jiff::tz::TimeZone::system();
    state.shared.auto_sync_interval = local
        .remote
        .as_ref()
        .filter(|r| r.auto_sync && !opts.no_auto_sync)
        .map(|r| r.interval);
    let (results_tx, results) = std::sync::mpsc::channel();
    let jobs = StoreJobs::new(store.clone(), &opts.actor);
    // The temporary copies of `O` go when the TUI exits, not when the worker thread is reaped.
    let _copies = jobs.copies_guard();
    let mut git = crate::gitjob::GitWorker::spawn(
        store.clone(),
        std::sync::Arc::new(noted_git::RealGit::new()),
        results_tx.clone(),
    );
    let worker = Worker::spawn(Box::new(jobs), results_tx);
    let mut store_io = StoreIo::spawn({
        let store = store.clone();
        let actor = opts.actor.clone();
        move |effect| perform(&store, &actor, &effect).expect("only store effects go to StoreIo")
    });
    let mut term = term::Term::enter()?;
    #[cfg(unix)]
    term.watch({
        let stop = git.stopper();
        move || {
            stop.stop_and_wait(GIT_STOP_WAIT);
        }
    });
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let size = terminal.size()?;
    let mut messages = VecDeque::from([
        Msg::Resize {
            width: size.width,
            height: size.height,
        },
        Msg::Tick(jiff::Timestamp::now()),
    ]);
    let mut tick = Instant::now();
    let mut drawn_size = None;
    while !state.quit && !term.interrupted() {
        for msg in results.try_iter() {
            if matches!(
                &msg,
                Msg::ArchiveDone { .. }
                    | Msg::SyncDone(_)
                    | Msg::ConflictDone {
                        action: ConflictAction::Restore | ConflictAction::Drop,
                        ..
                    }
            ) {
                store_io.submit(Effect::Reload)?;
            }
            messages.push_back(msg);
        }
        if let Some(seq) = changes
            .try_iter()
            .map(|c| c.seq)
            .max()
            .filter(|seq| *seq > state.shared.seq)
        {
            store_io.changed(seq);
        }
        let cadence = if state.animating() {
            Duration::from_millis(120)
        } else {
            Duration::from_secs(1)
        };
        if (state.animating() || state.shared.auto_sync_interval.is_some())
            && tick.elapsed() >= cadence
        {
            messages.push_back(Msg::Tick(jiff::Timestamp::now()));
            tick = Instant::now();
        }
        let mut editor_size = None;
        let redraw = process_messages(
            &mut state,
            &mut store_io,
            &mut messages,
            Instant::now(),
            |effect, state| match effect {
                Effect::Edit(id, hash) => {
                    term.suspend()?;
                    let result =
                        edit_draft(&store, &id, hash, &opts.actor, term::run_editor, |error| {
                            term.resume()?;
                            reset_editor_frame(&mut terminal)?;
                            let choice = ask_reopen(&term, &mut terminal, error)?;
                            if matches!(choice, DraftChoice::Reopen) {
                                term.suspend()?;
                            }
                            Ok(choice)
                        });
                    if let Err(err) = &result
                        && !term::is_active()
                    {
                        // Also leave the complete path on the normal screen after quitting.
                        eprintln!("noted: error: {err:#}");
                    }
                    if matches!(result, Ok(Msg::Quit)) || term.interrupted() {
                        return Ok(Some(Msg::Quit));
                    }
                    if !term::is_active() {
                        term.resume()?;
                    }
                    reset_editor_frame(&mut terminal)?;
                    editor_size = Some(terminal.size()?);
                    Ok(Some(result.unwrap_or_else(|e| Msg::Edited {
                        id,
                        result: Err(format!("{e:#}")),
                    })))
                }
                Effect::Job(job) => {
                    worker.submit(job);
                    Ok(None)
                }
                Effect::Git(request) => {
                    // `update` made the job and its id with this effect.
                    if let Some(job) = &state.git {
                        git.submit(job.id, *request);
                    }
                    Ok(None)
                }
                Effect::CancelGit(id) => {
                    git.cancel(id);
                    Ok(None)
                }
                other => Ok(terminal_effect(other)
                    .err()
                    .map(|e| Msg::Failed(e.to_string()))),
            },
        )?;
        if state.quit || term.interrupted() {
            break;
        }
        if let Some(size) = editor_size
            && (size.width, size.height) != state.shared.size
        {
            messages.push_back(Msg::Resize {
                width: size.width,
                height: size.height,
            });
        }
        if redraw {
            let area = terminal.draw(|frame| view(&state, frame))?.area;
            drawn_size = Some((area.width, area.height));
        }
        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                Event::Key(k)
                    if k.kind != KeyEventKind::Release
                        && k.code == KeyCode::Char('c')
                        && k.modifiers.contains(KeyModifiers::CONTROL) =>
                {
                    messages.push_back(Msg::Quit)
                }
                Event::Paste(text) => messages.push_back(Msg::Paste(text)),
                Event::Key(k)
                    if k.code == KeyCode::Enter
                        && k.kind != KeyEventKind::Release
                        && state.prompt.as_ref().is_some_and(|p| p.tag == "palette") =>
                {
                    // Input can arrive before the resize event. Only activate a choice in
                    // the geometry already drawn; otherwise redraw and wait for a fresh Enter.
                    let size = terminal.size()?;
                    let current = (size.width, size.height);
                    if drawn_size == Some(current) && state.shared.size == current {
                        messages.push_back(Msg::Key(k));
                    } else {
                        messages.push_back(Msg::Resize {
                            width: size.width,
                            height: size.height,
                        });
                    }
                }
                Event::Key(k) => messages.push_back(Msg::Key(k)),
                Event::Resize(width, height) => messages.push_back(Msg::Resize { width, height }),
                _ => (),
            }
        } else if state.view == ViewId::Editor && state.editor.preview_pending {
            messages.push_back(Msg::RefreshEditorPreview);
        }
    }
    term.finishing();
    let draft = (state.view == ViewId::Editor)
        .then(|| views::editor::unsaved_text(&state.editor))
        .flatten()
        .map(|text| term::write_draft(&store, &text));
    if state.git.is_some() && !term.interrupted() {
        // The join can take seconds against a git that ignores the stop; a failed draw is no reason
        // to skip it, and after a signal the terminal may be gone, so nothing is drawn then.
        state.shared.message = Some(Message::notice("stopping git"));
        let _ = terminal.draw(|frame| view(&state, frame));
    }
    git.shutdown();
    // After a signal the terminal may already be gone; the job is stopped, so the error is moot.
    if let Err(err) = term.suspend()
        && !term.interrupted()
    {
        return Err(err.into());
    }
    if let Some(path) = draft {
        eprintln!("draft retained at {}", path?.display());
    }
    Ok(())
}

fn process_messages(
    state: &mut State,
    store_io: &mut StoreIo,
    messages: &mut VecDeque<Msg>,
    now: Instant,
    mut external: impl FnMut(Effect, &State) -> io::Result<Option<Msg>>,
) -> io::Result<bool> {
    store_io.poll(now, messages)?;
    let redraw = messages.iter().any(|m| !matches!(m, Msg::Tick(_)))
        || (!messages.is_empty() && state.animating());
    for msg in messages.drain(..) {
        dispatch(state, msg, |effect, state| {
            route_io(store_io, effect, |effect| external(effect, state))
        })?;
        if state.quit {
            break;
        }
    }
    Ok(redraw)
}

fn route_io(
    store_io: &mut StoreIo,
    effect: Effect,
    external: impl FnOnce(Effect) -> io::Result<Option<Msg>>,
) -> io::Result<Option<Msg>> {
    match effect {
        Effect::Reload
        | Effect::LoadItem(_)
        | Effect::LoadWorkflow(_)
        | Effect::WriteDraft(_)
        | Effect::Op { .. } => {
            store_io.submit(effect)?;
            Ok(None)
        }
        other => external(other),
    }
}

fn terminal_effect(effect: Effect) -> anyhow::Result<()> {
    match effect {
        Effect::Copy(text) => {
            let mut stdout = io::stdout().lock();
            stdout.write_all(term::osc52(&text).as_bytes())?;
            stdout.flush()?;
        }
        Effect::OpenUrl(url) => {
            anyhow::ensure!(
                url.starts_with("http://") || url.starts_with("https://"),
                "expected an http or https URL"
            );
            open::that_detached(url)?;
        }
        _ => unreachable!("store, job and editor effects already dispatched"),
    }
    Ok(())
}

enum DraftChoice {
    Reopen,
    Cancel,
    Quit,
}

fn reset_editor_frame(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> io::Result<()> {
    // Invalidate the pre-editor frame without querying the cursor position (which can
    // block on a terminal reply while the user is answering the prompt).
    crossterm::execute!(
        io::stdout(),
        crossterm::terminal::Clear(crossterm::terminal::ClearType::All)
    )?;
    *terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    Ok(())
}

fn ask_reopen(
    term: &term::Term,
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    error: &str,
) -> io::Result<DraftChoice> {
    loop {
        terminal.draw(|frame| {
            let [reason, question] =
                Layout::vertical([Constraint::Fill(1), Constraint::Length(2)]).areas(frame.area());
            frame.render_widget(
                Paragraph::new(error).wrap(ratatui::widgets::Wrap { trim: false }),
                reason,
            );
            frame.render_widget(
                Paragraph::new("reopen this draft? [y] yes  [n] cancel  [q] quit")
                    .wrap(ratatui::widgets::Wrap { trim: false }),
                question,
            );
        })?;
        loop {
            if term.interrupted() {
                return Ok(DraftChoice::Quit);
            }
            if !event::poll(Duration::from_millis(50))? {
                continue;
            }
            match event::read()? {
                Event::Resize(..) => break,
                Event::Key(k) if k.kind == KeyEventKind::Press => match (k.code, k.modifiers) {
                    (KeyCode::Char('c'), KeyModifiers::CONTROL)
                    | (KeyCode::Char('q'), KeyModifiers::NONE) => return Ok(DraftChoice::Quit),
                    (KeyCode::Char('y'), KeyModifiers::NONE) => return Ok(DraftChoice::Reopen),
                    (KeyCode::Char('n') | KeyCode::Esc, KeyModifiers::NONE) => {
                        return Ok(DraftChoice::Cancel);
                    }
                    _ => (),
                },
                _ => (),
            }
        }
    }
}

fn edit_draft(
    store: &Store,
    id: &ItemId,
    expected: Hash,
    actor: &str,
    mut editor: impl FnMut(&std::path::Path) -> io::Result<()>,
    mut ask: impl FnMut(&str) -> io::Result<DraftChoice>,
) -> anyhow::Result<Msg> {
    let (bytes, hash) = store
        .read(&noted_core::DocPath::item(id))?
        .ok_or_else(|| anyhow::anyhow!("item {id} not found"))?;
    anyhow::ensure!(hash == expected, "item {id} changed; reload before editing");
    let dir = term::draft_directory(store)?;
    let path = dir.path().join(format!("{id}.md"));
    std::fs::write(&path, bytes)?;
    loop {
        editor(&path)?;
        let mut draft = Vec::new();
        std::fs::File::open(&path)?
            .take(noted_core::limits::MAX_DOC_BYTES + 1)
            .read_to_end(&mut draft)?;
        let error = if draft.len() as u64 > noted_core::limits::MAX_DOC_BYTES {
            anyhow::anyhow!(
                "draft exceeds the {} byte limit",
                noted_core::limits::MAX_DOC_BYTES
            )
        } else {
            match ops::save_edited_item(store, id, &draft, expected, actor) {
                Ok(_) => {
                    return Ok(Msg::Edited {
                        id: *id,
                        result: Ok(()),
                    });
                }
                Err(e @ (OpError::Invalid(_) | OpError::Cycle { .. })) => e.into(),
                Err(OpError::NotFound(parent)) if parent != *id => OpError::NotFound(parent).into(),
                Err(e) => return Err(term::retain_draft(dir, &path, e.into())),
            }
        };
        match ask(&error.to_string())? {
            DraftChoice::Reopen => continue,
            DraftChoice::Cancel => return Err(error),
            DraftChoice::Quit => return Ok(Msg::Quit),
        }
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            config: StoreConfig::new(ItemId::from_parts(0, 0), ""),
            config_hash: Hash::of(&[]),
            vim: false,
            timed: false,
            store_name: Default::default(),
            index: Default::default(),
            workflows: Default::default(),
            default_workflow: Default::default(),
            seq: Default::default(),
            clone_dirs: Default::default(),
            repos_dir: Default::default(),
            actor: Default::default(),
            theme: Default::default(),
            size: Default::default(),
            now: Default::default(),
            zone: jiff::tz::TimeZone::UTC,
            sync: Default::default(),
            auto_sync_interval: Default::default(),
            message: Default::default(),
        }
    }
}

impl Shared {
    /// Today at the last tick in the display zone.
    pub fn today(&self) -> jiff::civil::Date {
        noted_core::todo::date_in_zone(self.now, &self.zone)
    }

    /// The layout class of the terminal.
    pub fn class(&self) -> SizeClass {
        size_class(self.size)
    }
}

impl State {
    /// The git job that runs, if any.
    pub fn git_job(&self) -> Option<&crate::gitjob::Running> {
        self.git.as_ref()
    }

    /// Whether the frame needs an animation tick.
    pub fn animating(&self) -> bool {
        self.shared.sync == SyncIndicator::Syncing
            || self.fetches > 0
            || (self.view == ViewId::Editor && self.preview.is_none() && self.editor.highlighting())
    }
    /// The first state for a store: the snapshot, the options, every view in its default.
    pub fn new(snapshot: Snapshot, opts: &TuiOptions, has_remote: bool) -> State {
        let mut state = Self::with_options(opts, has_remote);
        state.shared.reload(&snapshot);
        state
    }

    fn with_options(opts: &TuiOptions, has_remote: bool) -> State {
        let mut state = State::default();
        state.shared.actor.clone_from(&opts.actor);
        state.shared.theme.ascii = opts.ascii;
        state.shared.vim = opts.vim;
        if has_remote {
            state.shared.sync = SyncIndicator::Unknown;
        }
        state
    }

    fn go(&mut self, view: ViewId) {
        if self.view != view {
            self.remember();
            self.view = view;
        }
    }

    fn remember(&mut self) {
        self.back.push(Destination {
            view: self.view,
            item: if self.view == ViewId::Item {
                self.item.location()
            } else {
                None
            },
        });
    }
}

impl Shared {
    fn reload(&mut self, snapshot: &Snapshot) {
        self.store_name.clone_from(&snapshot.store_name);
        self.config.clone_from(&snapshot.config);
        self.config_hash = snapshot.config_hash;
        self.index.clone_from(&snapshot.index);
        self.workflows.clone_from(&snapshot.workflows);
        self.default_workflow.clone_from(&snapshot.default_workflow);
        self.seq = snapshot.seq;
        self.clone_dirs.clone_from(&snapshot.clone_dirs);
        self.repos_dir.clone_from(&snapshot.repos_dir);
    }

    fn sync_failed(&mut self, err: &JobFailed) {
        self.message = Some(Message::error(&err.message));
        if err.offline {
            self.sync = SyncIndicator::Offline;
        } else if self.sync == SyncIndicator::Syncing {
            self.sync = SyncIndicator::Unknown;
        }
    }
}

/// Reads a [`Snapshot`] from the store.
pub fn snapshot(store: &Store) -> anyhow::Result<Snapshot> {
    // Read the watermark first: a notification racing the build must cause another reload.
    let seq = store.plan_head()?;
    let (config, config_hash) = ops::load_config(store)?;
    Ok(Snapshot {
        store_name: config.name.clone(),
        default_workflow: config.todo.default_workflow.clone(),
        config,
        config_hash,
        seq,
        workflows: ops::list_workflows(store)?,
        index: Arc::new(Index::build(store)?),
        clone_dirs: noted_core::repository::clone_dirs(store),
        repos_dir: std::path::absolute(store.state_dir().join("repos"))
            .unwrap_or_else(|_| store.state_dir().join("repos")),
    })
}

/// Carries out an effect that needs only the store (`Reload`, `LoadItem`, `Op`) and returns
/// its answer; `None` for every other effect. Used by the event loop and by tests.
pub fn perform(store: &Store, actor: &str, effect: &Effect) -> Option<Msg> {
    match effect {
        Effect::WriteDraft(text) => Some(Msg::DraftWritten(
            term::write_draft(store, text).map_err(|e| e.to_string()),
        )),
        Effect::Reload => Some(match snapshot(store) {
            Ok(s) => Msg::Reloaded(Box::new(s)),
            Err(e) => Msg::Failed(e.to_string()),
        }),
        Effect::LoadWorkflow(slug) => Some(Msg::WorkflowLoaded(Box::new(WorkflowLoaded {
            slug: slug.clone(),
            result: ops::load_workflow(store, slug).map_err(|error| error.to_string()),
        }))),
        Effect::LoadItem(id) => {
            let result = ops::load_item(store, id)
                .map(|(item, hash)| {
                    let local_blobs = item
                        .resources
                        .iter()
                        .filter_map(|r| r.archive)
                        .filter(|h| store.has_blob(h))
                        .collect();
                    let files = item
                        .resources
                        .iter()
                        .filter_map(|r| r.file)
                        .map(|blob| {
                            let meta = store.blob_meta(&blob).ok().flatten();
                            FileState {
                                blob,
                                description: meta.as_ref().map(|m| (m.media_type.clone(), m.size)),
                                file_name: meta.and_then(|m| m.file_name),
                                here: store.has_blob(&blob),
                            }
                        })
                        .collect();
                    ItemDetail {
                        item,
                        hash,
                        local_blobs,
                        files,
                    }
                })
                .map_err(|e| e.to_string());
            Some(Msg::ItemLoaded(Box::new(ItemLoaded { id: *id, result })))
        }
        Effect::Op { owner, request } => {
            let result = mutate(store, actor, request).map_err(|e| OpFailed {
                stale: e.is_stale(),
                message: e.to_string(),
            });
            Some(Msg::OpDone(Box::new(OpDone {
                owner: *owner,
                request: *request.clone(),
                result,
            })))
        }
        _ => None,
    }
}

fn mutate(store: &Store, actor: &str, request: &OpRequest) -> Result<OpOk, OpError> {
    let mut ok = OpOk::default();
    let change = match request {
        OpRequest::SetLabels {
            id,
            add,
            remove,
            expect,
        } => ops::set_labels(store, id, add, remove, *expect, actor)?,
        OpRequest::MoveCard {
            observed,
            seq,
            id,
            column,
            slot,
            expect,
            config,
        } => ops::move_card(
            store,
            &observed.0,
            *seq,
            id,
            column.as_deref(),
            slot.clone(),
            *expect,
            config,
            actor,
        )?,
        OpRequest::SetColumns { columns, expect } => {
            ops::set_columns(store, columns, *expect, actor)?
        }
        OpRequest::DefineLabel { name, def, expect } => {
            ops::define_label(store, name, def.clone(), *expect, actor)?
        }
        OpRequest::BoardInit { config } => {
            ok.changes = ops::board_init(store, config, actor)?;
            return Ok(ok);
        }
        OpRequest::SetResourceNote {
            id,
            resource,
            note,
            expect,
        } => ops::set_resource_note(store, id, resource, note.clone(), *expect, actor)?,
        OpRequest::EditWorkflow { slug, edit, expect } => {
            ops::edit_workflow(store, slug, edit.clone(), *expect, actor)?
        }
        OpRequest::Create(observed, new) => {
            let (id, change) = ops::create_item(store, &observed.0, new.clone(), actor)?;
            ok.created = Some(id);
            change
        }
        OpRequest::Update { id, patch, expect } => {
            ops::update_item(store, id, patch.clone(), *expect, actor)?
        }
        OpRequest::Move {
            observed,
            id,
            to,
            expect,
        } => ops::move_item(store, &observed.0, id, *to, *expect, actor)?,
        OpRequest::Delete { observed, id, mode } => {
            ok.changes = ops::delete_item(store, &observed.0, id, *mode, actor)?;
            return Ok(ok);
        }
        OpRequest::SetStage {
            id,
            stage,
            status,
            expect,
        } => ops::set_stage(store, id, stage, *status, *expect, actor)?,
        OpRequest::EditStages { id, edit, expect } => {
            ops::edit_stages(store, id, edit.clone(), *expect, actor)?
        }
        OpRequest::SetCancelled {
            id,
            cancelled,
            expect,
        } => ops::set_cancelled(store, id, *cancelled, *expect, actor)?,
        OpRequest::AddResource { id, new, expect } => {
            let (rid, change) = ops::add_resource(store, id, new.clone(), *expect, actor)?;
            ok.resource = Some(rid);
            change
        }
        OpRequest::RemoveResource {
            id,
            resource,
            expect,
        } => ops::remove_resource(store, id, resource, *expect, actor)?,
        OpRequest::EditResource {
            id,
            resource,
            patch,
            expect,
        } => match ops::edit_resource(store, id, resource, patch.clone(), *expect, actor)? {
            Some(change) => change,
            None => return Ok(ok),
        },
        OpRequest::AddRepository {
            id,
            input,
            title,
            expect,
        } => {
            let new = NewRepository {
                input: input.clone(),
                title: title.clone(),
                note: None,
            };
            let (rid, change) = ops::add_repository(store, id, new, *expect, actor)?;
            ok.resource = Some(rid);
            change
        }
        OpRequest::EditRepository {
            id,
            resource,
            patch,
            expect,
        } => match ops::edit_repository(store, id, resource, patch.clone(), *expect, actor)? {
            Some(change) => change,
            None => return Ok(ok),
        },
        OpRequest::RenameLabel { from, to, config } => {
            ok.changes = ops::rename_label(store, from, to, config, actor)?;
            return Ok(ok);
        }
        // The path is read and the file hashed on the worker (`Job::AttachFile`), never here.
        OpRequest::AttachFile { .. } => {
            return Err(OpError::Store(noted_core::StoreError::Io(
                io::Error::other("a file is attached by the worker"),
            )));
        }
    };
    ok.changes.push(change);
    Ok(ok)
}

/// Test helper: feeds the messages into `update` one by one, carries out the store effects
/// with [`perform`] (and a reload after each op) until none is left, and returns the other
/// effects in order.
pub fn drive(state: &mut State, store: &Store, msgs: impl IntoIterator<Item = Msg>) -> Vec<Effect> {
    let mut other = Vec::new();
    for msg in msgs {
        let actor = state.shared.actor.clone();
        let result: Result<(), std::convert::Infallible> = dispatch(state, msg, |effect, _| {
            let reply = perform(store, &actor, &effect);
            if reply.is_none() {
                other.push(effect);
            }
            Ok(reply)
        });
        let Ok(()) = result;
    }
    other
}

fn dispatch<E>(
    state: &mut State,
    msg: Msg,
    mut execute: impl FnMut(Effect, &State) -> Result<Option<Msg>, E>,
) -> Result<(), E> {
    let mut work: VecDeque<_> = update(state, msg).into();
    while let Some(effect) = work.pop_front() {
        let refresh = matches!(effect, Effect::Op { .. } | Effect::Edit(..));
        if let Some(answer) = execute(effect, state)? {
            work.extend(update(state, answer));
            // Even an I/O error can follow a committed change. Refresh, never retry.
            if refresh {
                work.push_back(Effect::Reload);
            }
        }
    }
    Ok(())
}

/// Test helper: the frame that [`view`] draws at the given size, as text with one line per
/// row and trailing spaces removed.
pub fn render_to_string(state: &State, width: u16, height: u16) -> String {
    render_frame(state, width, height, view)
}

fn render_buffer(
    state: &State,
    width: u16,
    height: u16,
    draw: fn(&State, &mut Frame),
) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("in-memory backend");
    let mut sized = state.clone();
    sized.shared.size = (width, height);
    terminal.draw(|f| draw(&sized, f)).expect("in-memory frame");
    terminal.backend().buffer().clone()
}

/// Record consecutive cell runs with their foreground, background and modifiers on each row.
pub fn render_styled(state: &State, width: u16, height: u16) -> String {
    use std::fmt::Write as _;
    let buf = render_buffer(state, width, height, view);
    let mut result = String::new();
    for y in 0..height {
        let mut x = 0;
        while x < width {
            let start = x;
            let style = buf[(x, y)].style();
            let mut text = String::new();
            while x < width && buf[(x, y)].style() == style {
                text.push_str(buf[(x, y)].symbol());
                x += 1;
            }
            writeln!(
                result,
                "{y}:{start}..{x} {:?}/{:?} {:?} {:?}",
                style.fg.unwrap_or_default(),
                style.bg.unwrap_or_default(),
                style.add_modifier,
                text.trim_end()
            )
            .expect("String write");
        }
    }
    result
}

fn render_frame(state: &State, width: u16, height: u16, draw: fn(&State, &mut Frame)) -> String {
    let buf = render_buffer(state, width, height, draw);
    let mut rows = Vec::new();
    for y in 0..height {
        let mut row = String::new();
        let mut x = 0;
        while x < width {
            let symbol = buf[(x, y)].symbol();
            row.push_str(symbol);
            x = x.saturating_add(unicode_width::UnicodeWidthStr::width(symbol).max(1) as u16);
        }
        rows.push(row.trim_end().to_owned());
    }
    rows.join("\n")
}

/// A text field edited independently of an item body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextTarget {
    StageNote { id: ItemId, stage: String },
    ResourceNote { id: ItemId, resource: String },
    StageDescription { slug: String, stage: StageKey },
}
/// A workflow and its revision, or the reason it could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowLoaded {
    pub slug: String,
    pub result: Result<Option<(Workflow, Hash)>, String>,
}
/// Bindings available in the command section.
pub fn available(state: &State) -> Vec<&'static Binding> {
    keymap::available(state)
        .into_iter()
        .filter(|(binding, _)| binding.action != Action::Palette)
        .map(|(binding, _)| binding)
        .collect()
}

impl Shared {
    /// Shared highlighting allowance for a rendered page.
    pub fn budget(&self) -> noted_highlight::Budget {
        self.highlight_budget(noted_core::limits::HIGHLIGHT_PAGE_TIME)
    }
    /// Highlighting allowance for one editor draw.
    pub fn step_budget(&self) -> noted_highlight::Budget {
        self.highlight_budget(noted_core::limits::HIGHLIGHT_STEP_TIME)
    }
    fn highlight_budget(&self, time: Duration) -> noted_highlight::Budget {
        use noted_core::limits::HIGHLIGHT_MAX_BYTES;
        if self.timed {
            noted_highlight::Budget::new(HIGHLIGHT_MAX_BYTES, time)
        } else {
            noted_highlight::Budget::bytes(HIGHLIGHT_MAX_BYTES)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_end_uses_the_compact_body_with_a_recovery_error() {
        let mut state = State::default();
        let text = (0..80)
            .map(|n| format!("archive line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        state.preview = Some(crate::widgets::archive::Preview::new(
            Hash::of(text.as_bytes()),
            text,
            32,
        ));
        state.shared.message = Some(Message::error(format!(
            "draft retained at {}last.md",
            "/directory".repeat(45)
        )));
        update(
            &mut state,
            Msg::Resize {
                width: 32,
                height: 7,
            },
        );
        let press = |code| Msg::Key(KeyEvent::new(code, KeyModifiers::NONE));
        update(&mut state, press(KeyCode::End));
        let frame = render_to_string(&state, 32, 7);
        assert!(frame.contains("archive line 79") && frame.contains("m: read error details"));
        update(&mut state, press(KeyCode::Char('m')));
        update(&mut state, press(KeyCode::End));
        assert!(
            render_to_string(&state, 32, 7)
                .replace('\n', "")
                .contains("last.md")
        );
        update(&mut state, press(KeyCode::Esc));
        assert_eq!(render_to_string(&state, 32, 7), frame);
    }

    #[test]
    fn event_loop_routes_workflow_reads_to_local_io() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "Notebook").unwrap();
        let expected = ops::load_workflow(&store, "simple").unwrap().unwrap();
        let mut io = StoreIo::spawn(move |effect| perform(&store, "test", &effect).unwrap());
        for (slug, expected) in [("simple", Some(expected)), ("missing", None)] {
            let reply = route_io(&mut io, Effect::LoadWorkflow(slug.into()), |_| {
                panic!("terminal effect")
            })
            .unwrap();
            assert!(reply.is_none());
            let start = Instant::now();
            loop {
                let mut messages = VecDeque::new();
                io.poll(Instant::now(), &mut messages).unwrap();
                if let Some(reply) = messages
                    .into_iter()
                    .find(|m| matches!(m, Msg::WorkflowLoaded(_)))
                {
                    assert_eq!(
                        reply,
                        Msg::WorkflowLoaded(Box::new(WorkflowLoaded {
                            slug: slug.into(),
                            result: Ok(expected)
                        }))
                    );
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "workflow reply missing"
                );
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn input_and_quit_while_snapshot_is_blocked() {
        let (started, reading) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let mut store_io = StoreIo::spawn(move |effect| {
            assert_eq!(effect, Effect::Reload);
            started.send(()).unwrap();
            blocked
                .recv_timeout(Duration::from_secs(5))
                .expect("the UI can quit before the read completes");
            Msg::Failed("reader released".into())
        });
        let mut state = State::default();
        let mut turn = |state: &mut State, mut msgs: VecDeque<Msg>| {
            process_messages(state, &mut store_io, &mut msgs, Instant::now(), |_, _| {
                Ok(None)
            })
            .unwrap()
        };
        turn(&mut state, VecDeque::new());
        reading.recv_timeout(Duration::from_secs(5)).unwrap();
        for (key, view) in [('2', ViewId::Items), ('q', ViewId::Items)] {
            let msg = Msg::Key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
            assert!(turn(&mut state, VecDeque::from([msg])));
            assert_eq!(state.view, view);
        }
        assert!(state.quit);
        drop(store_io);
        release.send(()).unwrap();
    }

    #[test]
    fn empty_frames() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "Notebook").unwrap();
        let state = State::new(snapshot(&store).unwrap(), &TuiOptions::default(), false);
        // Freeze only the shell and its placeholder; each view owns snapshots of its content.
        let placeholder = |s: &State, f: &mut Frame| draw_frame(s, f, draw_placeholder);
        insta::assert_snapshot!("empty_80x24", render_frame(&state, 80, 24, placeholder));
        insta::assert_snapshot!("empty_40x12", render_frame(&state, 40, 12, placeholder));
        for (w, h) in [(80, 24), (40, 12)] {
            let actual = render_to_string(&state, w, h);
            assert_eq!(actual.lines().count(), usize::from(h));
            assert_eq!(
                actual.lines().last(),
                render_frame(&state, w, h, placeholder).lines().last()
            );
        }
    }

    #[test]
    fn full_file_editor_uses_a_private_draft_and_observed_hash() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let (id, _) = ops::create_item(
            &store,
            &Index::default(),
            NewItem {
                title: "Initial title".into(),
                body: "original body\n".into(),
                ..Default::default()
            },
            "test",
        )
        .unwrap();
        let path = noted_core::DocPath::item(&id);
        let (original, hash) = store.read(&path).unwrap().unwrap();
        edit_draft(
            &store,
            &id,
            hash,
            "editor",
            |draft| {
                assert!(draft.starts_with(store.dir().join(".noted")));
                assert_eq!(std::fs::read(draft)?, original);
                let updated = String::from_utf8(original.clone())
                    .unwrap()
                    .replace("Initial title", "New title")
                    .replace("original body", "new body");
                std::fs::write(draft, updated)
            },
            |_| panic!("valid draft"),
        )
        .unwrap();
        let (item, hash) = ops::load_item(&store, &id).unwrap();
        assert_eq!(item.title, "New title");
        assert_eq!(item.body, "new body\n");
        let err = edit_draft(
            &store,
            &id,
            hash,
            "editor",
            |draft| {
                ops::update_item(
                    &store,
                    &id,
                    ItemPatch {
                        title: Some("Concurrent change".into()),
                        ..Default::default()
                    },
                    Expect::Hash(hash),
                    "other",
                )
                .unwrap();
                std::fs::write(draft, &original)
            },
            |_| panic!("a stale save is final"),
        )
        .unwrap_err();
        assert!(err.downcast_ref::<OpError>().unwrap().is_stale());
        let message = err.to_string();
        let retained = message.strip_prefix("draft retained at ").unwrap();
        assert_eq!(std::fs::read(retained).unwrap(), original);
        let mut state = State::default();
        update(
            &mut state,
            Msg::Edited {
                id,
                result: Err(format!("{err:#}")),
            },
        );
        assert!(
            render_to_string(&state, 40, 24)
                .replace('\n', "")
                .contains(retained)
        );
        assert_eq!(
            ops::load_item(&store, &id).unwrap().0.title,
            "Concurrent change"
        );
    }

    #[test]
    fn invalid_draft_can_be_corrected_declined_or_go_stale_between_attempts() {
        for outcome in ["correct", "decline", "concurrent"] {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::init(dir.path(), "notebook").unwrap();
            let (id, _) = ops::create_item(
                &store,
                &Index::default(),
                NewItem {
                    title: "Before".into(),
                    ..Default::default()
                },
                "test",
            )
            .unwrap();
            let path = noted_core::DocPath::item(&id);
            let history = noted_core::DocPath::events(&id);
            let (original, hash) = store.read(&path).unwrap().unwrap();
            let before_log = store.read(&history).unwrap();
            let before_seq = store.head_seq();
            let mut outside = None;
            let mut previous = None;
            let mut prompts = 0;
            let result = edit_draft(
                &store,
                &id,
                hash,
                "editor",
                |draft| {
                    if let Some(first) = &previous {
                        assert_eq!(draft, first);
                        assert_eq!(std::fs::read(draft)?, b"unfinished paper notes\n");
                        std::fs::write(
                            draft,
                            String::from_utf8(original.clone())
                                .unwrap()
                                .replace("Before", "Corrected"),
                        )
                    } else {
                        previous = Some(draft.to_owned());
                        std::fs::write(draft, b"unfinished paper notes\n")
                    }
                },
                |error| {
                    assert_eq!(prompts, 0, "unexpected second retry prompt: {error}");
                    prompts += 1;
                    assert_eq!(store.read(&path).unwrap().unwrap().0, original);
                    assert_eq!(store.read(&history).unwrap(), before_log);
                    assert_eq!(store.head_seq(), before_seq);
                    if outcome == "concurrent" {
                        ops::update_item(
                            &store,
                            &id,
                            ItemPatch {
                                title: Some("Outside".into()),
                                ..Default::default()
                            },
                            Expect::Hash(hash),
                            "other",
                        )
                        .unwrap();
                        outside = Some((
                            store.read(&path).unwrap(),
                            store.read(&history).unwrap(),
                            store.head_seq(),
                        ));
                    }
                    Ok(if outcome == "decline" {
                        DraftChoice::Cancel
                    } else {
                        DraftChoice::Reopen
                    })
                },
            );
            assert_eq!(prompts, 1);
            assert_eq!(previous.unwrap().exists(), outcome == "concurrent");
            match outcome {
                "correct" => {
                    assert!(matches!(result, Ok(Msg::Edited { result: Ok(()), .. })));
                    assert_eq!(ops::load_item(&store, &id).unwrap().0.title, "Corrected");
                }
                "decline" => {
                    assert!(result.is_err());
                    assert_eq!(store.head_seq(), before_seq);
                    assert_eq!(store.read(&history).unwrap(), before_log);
                    assert_eq!(store.read(&path).unwrap().unwrap().0, original);
                }
                _ => {
                    assert!(
                        result
                            .unwrap_err()
                            .downcast_ref::<OpError>()
                            .unwrap()
                            .is_stale()
                    );
                    assert_eq!(
                        (
                            store.read(&path).unwrap(),
                            store.read(&history).unwrap(),
                            store.head_seq()
                        ),
                        outside.unwrap()
                    );
                }
            }
        }
    }
}
