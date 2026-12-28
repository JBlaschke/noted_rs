//! The item, its stages and its links.

use crate::gitjob::{
    GitAnswer, GitKind, GitRequest, Running, failure_sentence, report_sentence, wrote_pin,
};
use crate::widgets::panel::Panel;
use crossterm::event::KeyCode;
use noted_core::{
    Expect, Hash, ItemId, Kind, StageStatus,
    index::links,
    item::ResourceKind,
    ops::{NewItem, NewResource, Placement, RepositoryPatch, ResourcePatch, StagesEdit},
    repository::{AddressKind, HTTP_NOTICE, RepoInput, check_address, clone_dir_name},
};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::{
    app::{
        Effect, FileState, ItemDetail, Message, Msg, ObservedIndex, OpRequest, SizeClass, State,
        ViewId,
    },
    keymap::{self, Action},
    widgets::{
        progress,
        prompt::{Answer, Prompt, PromptKind},
    },
};

const OWNER: ViewId = ViewId::Item;
/// The last entry of a new todo's workflow chooser (Q42): the todo starts with its own stages.
const OWN_STAGES: &str = "None, my own stages";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    EmptyStages,
    EmptyResources,
    Details,
    Relation(ItemId),
    Overflow,
    Stage(String),
    Body(usize),
    Url(String),
    Resource(String),
    Copy(String, Hash),
    Item(ItemId),
    Backlink(ItemId),
}

/// What a row of the Stages panel is as to the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Not a line of the graph.
    Text,
    /// A line of the graph.
    Graph,
}

#[derive(Debug, Clone)]
struct Row {
    line: Line<'static>,
    target: Option<Target>,
    section: &'static str,
    part: Part,
}

#[derive(Debug, Clone)]
pub(crate) struct ItemLocation {
    id: ItemId,
    selection: Option<(&'static str, Target)>,
}

#[derive(Debug, Clone)]
struct StagePrompt {
    item: ItemId,
    hash: Hash,
    stage: Option<String>,
}

/// The two prompts of a link, the address and then the title; `resource` is the link that is
/// edited (its id, address and title as stored) and `None` for a new one.
#[derive(Debug, Clone)]
struct LinkPrompt {
    item: ItemId,
    hash: Hash,
    resource: Option<(String, String, Option<String>)>,
    archived: bool,
    url: String,
    title: String,
}

/// The two prompts of a repository, the address with `#BRANCH` and then the title. `stored` is the
/// repository that is edited and `None` for a new one.
#[derive(Debug, Clone)]
struct RepositoryPrompt {
    item: ItemId,
    hash: Hash,
    stored: Option<StoredRepository>,
    address: String,
    title: String,
}

/// A repository as the view drew it: what an edit compares the typed texts with.
#[derive(Debug, Clone)]
struct StoredRepository {
    id: String,
    /// The text the address prompt was filled in with (cleaned, with `#BRANCH`).
    shown: String,
    address: String,
    git_ref: Option<String>,
    /// The first seven characters of the stored pin, cleaned for drawing.
    pin: Option<String>,
    title: Option<String>,
}

/// The two prompts of `f`, the path and then the title; the path stays as typed.
#[derive(Debug, Clone)]
struct FilePrompt {
    item: ItemId,
    hash: Hash,
    path: String,
    title: String,
}

#[derive(Debug, Clone)]
enum Pending {
    Link(LinkPrompt),
    Repository(RepositoryPrompt),
    File(FilePrompt),
    /// The new title of a file: item, hash, resource and the title as stored.
    FileTitle(ItemId, Hash, String, String),
    /// The bytes of a file that `s` saves.
    SaveFile(ItemId, Hash),
    RemoveResource(ItemId, Hash, String),
    /// `u` asked whether to fetch and pin the tip; the target is the item as drawn.
    UpdateRepository(Box<noted_git::Target>),
    Needs(StagePrompt, Vec<(String, String)>),
    Cancel(ItemId, Hash, bool),
    Tags(ItemId, Hash, Vec<String>),
    Stage(StagePrompt, Prompt),
    Workflow {
        observed: ObservedIndex,
        place: Placement,
        choices: Vec<String>,
    },
    Title {
        observed: ObservedIndex,
        new: NewItem,
    },
}

impl Pending {
    fn source(&self) -> Option<ItemId> {
        match self {
            Self::Needs(stage, _) | Self::Stage(stage, _) => Some(stage.item),
            Self::Cancel(id, ..)
            | Self::Tags(id, ..)
            | Self::RemoveResource(id, ..)
            | Self::FileTitle(id, ..)
            | Self::SaveFile(id, _) => Some(*id),
            Self::UpdateRepository(target) => Some(target.item),
            Self::Link(link) => Some(link.item),
            Self::Repository(repository) => Some(repository.item),
            Self::File(file) => Some(file.item),
            Self::Workflow { place, .. }
            | Self::Title {
                new: NewItem { place, .. },
                ..
            } => match place {
                Placement::First(parent) | Placement::Last(parent) => *parent,
                Placement::Before(id) | Placement::After(id) => Some(*id),
            },
        }
    }
}

#[derive(Debug, Clone)]
struct Draft {
    pending: Pending,
    prompt: Prompt,
}

/// The state of a clone that a git job read just now, with the stored values it was read for.
#[derive(Debug, Clone)]
struct Checked {
    item: ItemId,
    rid: String,
    address: String,
    git_ref: Option<String>,
    pin: Option<String>,
    state: noted_git::CloneState,
}

/// The requested item and the exact revision presented for editing.
#[derive(Debug, Clone, Default)]
pub struct ItemState {
    id: Option<ItemId>,
    detail: Option<ItemDetail>,
    error: Option<String>,
    rows: Vec<Row>,
    // Effective needs and cycle membership depend only on the displayed todo.
    needs_key: Option<(Hash, bool)>,
    needs: Vec<Option<Span<'static>>>,
    cursor: usize,
    /// The graph of the Stages panel holds its focus: the keys walk its nodes, and the cursor row
    /// is the selected node's. Only while the wide layout draws a graph (see [`rebuild`]).
    graph_focus: bool,
    /// The message of a repository write that the reload it causes must not replace.
    keep_message: bool,
    /// What `s`, `c` or `u` of this session found in a clone. It is shown while the stored values
    /// it was read for are the ones drawn, and it survives one reload: the one that the finished
    /// job asked for (`keep_checked`). Any other reload, and opening the item again, drops it.
    checked: Option<Checked>,
    /// The next reload is the one that the job which set `checked` asked for.
    keep_checked: bool,
    return_to: Option<(&'static str, Target)>,
    pending: Option<Pending>,
    submitted: Vec<(OpRequest, Draft)>,
    rejected: Vec<Draft>,
    /// The path and title of the last `f` that was answered "changed meanwhile", with its item;
    /// the next `f` on that item starts from them. Forgotten after an attach that worked and
    /// when the view opens another item.
    kept_file: Option<(ItemId, String, String)>,
    loading: bool,
}

impl ItemState {
    pub(crate) const READY: bool = true;

    pub(crate) fn title(&self) -> Option<&str> {
        self.detail.as_ref().map(|d| d.item.title.as_str())
    }

    fn target(&self) -> Option<&Target> {
        self.rows.get(self.cursor)?.target.as_ref()
    }

    /// The resource that the cursor is on, or in the note and copy rows of.
    fn resource(&self) -> Option<&noted_core::Resource> {
        let (Target::Resource(rid) | Target::Copy(rid, _)) = self.target()? else {
            return None;
        };
        self.detail.as_ref()?.item.resource(rid)
    }

    /// The selected resource when it is a repository.
    fn repository(&self) -> Option<&noted_core::Resource> {
        self.resource()
            .filter(|r| r.kind() == ResourceKind::Repository)
    }

    /// The path of the selected repository's clone, when this device has one.
    fn clone_path(&self, shared: &crate::app::Shared) -> Option<std::path::PathBuf> {
        let name = clone_dir_name(&self.detail.as_ref()?.item.id, &self.repository()?.id)?;
        let repository = self.repository()?.repository()?;
        repository.kind().ok()?;
        shared
            .clone_dirs
            .contains(&name)
            .then(|| shared.repos_dir.join(name))
    }

    /// The selected file resource: its blob and what the store holds of it.
    fn file(&self) -> Option<(Hash, Option<&FileState>)> {
        let blob = self.resource()?.file?;
        let held = self.detail.as_ref()?.files.iter().find(|f| f.blob == blob);
        Some((blob, held))
    }

    /// The selected file when its description is there: blob, stored type and size.
    fn described_file(&self) -> Option<(Hash, &str, u64)> {
        let (blob, held) = self.file()?;
        let (media, size) = held?.description.as_ref()?;
        Some((blob, media, *size))
    }

    fn on_resources(&self) -> bool {
        matches!(
            self.target(),
            Some(Target::Resource(_) | Target::Copy(..) | Target::EmptyResources)
        )
    }

    fn stage_status(&self) -> Option<StageStatus> {
        let Some(Target::Stage(id)) = self.target() else {
            return None;
        };
        let todo = self.detail.as_ref()?.item.todo.as_ref()?;
        todo.stages.iter().find(|s| &s.id == id).map(|s| s.status)
    }

    fn next_row(&self, action: Action) -> Option<usize> {
        let section = self.rows.get(self.cursor)?.section;
        let mut choices = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.target.is_some());
        let (i, _) = match action {
            Action::First => choices.next(),
            Action::Last => choices.next_back(),
            Action::Down => choices.find(|(i, r)| *i > self.cursor && section == r.section),
            Action::Up => choices.rfind(|(i, r)| *i < self.cursor && section == r.section),
            Action::NextTab => choices.find(|(i, r)| *i > self.cursor && section != r.section),
            Action::PrevTab => choices.rfind(|(i, r)| *i < self.cursor && section != r.section),
            _ => None,
        }?;
        (i != self.cursor).then_some(i)
    }

    pub(crate) fn hint_actions(&self) -> &'static [(Action, &'static str)] {
        if self.graph_focus {
            return &[
                (Action::Tick, "tick"),
                (Action::SetStatus, "status"),
                (Action::EditNeeds, "needs"),
                (Action::Collapse, "previous layer"),
                (Action::Expand, "next layer"),
                (Action::NextTab, "region"),
            ];
        }
        if matches!(self.target(), Some(Target::Stage(_))) {
            return &[
                (Action::Tick, "tick"),
                (Action::SetStatus, "status"),
                (Action::EditNeeds, "needs"),
                (Action::Edit, "stage text"),
            ];
        }
        if matches!(self.target(), Some(Target::Resource(_) | Target::Copy(..))) {
            if let Some(repository) = self.repository() {
                if repository.repository().is_some_and(|r| r.kind().is_err()) {
                    return &[
                        (Action::Rename, "address"),
                        (Action::Edit, "note"),
                        (Action::Delete, "remove"),
                        (Action::NextTab, "region"),
                    ];
                }
                return &[
                    (Action::CancelReopen, "clone"),
                    (Action::UpdateRepository, "update"),
                    (Action::SetStatus, "state"),
                    (Action::Rename, "edit"),
                    (Action::CopyPath, "path"),
                    (Action::CopyLink, "command"),
                    (Action::AddRepository, "add repo"),
                    (Action::Edit, "note"),
                    (Action::Delete, "remove"),
                    (Action::NextTab, "region"),
                ];
            }
            if self.file().is_some() {
                return &[
                    (Action::AttachFile, "attach"),
                    (Action::AddStage, "add link"),
                    (Action::Rename, "title"),
                    (Action::OpenFile, "open"),
                    (Action::SetStatus, "save"),
                    (Action::OpenLink, "show"),
                    (Action::Edit, "note"),
                    (Action::Delete, "remove"),
                    (Action::NextTab, "region"),
                ];
            }
            return &[
                (Action::AddStage, "add"),
                (Action::AttachFile, "attach"),
                (Action::Rename, "edit"),
                (Action::Delete, "remove"),
                (Action::Edit, "note"),
                (Action::OpenLink, "open"),
                (Action::Archive, "archive"),
                (Action::NextTab, "region"),
            ];
        }
        if matches!(self.target(), Some(Target::EmptyResources)) {
            return &[
                (Action::AddStage, "add link"),
                (Action::AddRepository, "add repo"),
                (Action::AttachFile, "attach file"),
                (Action::NextTab, "region"),
            ];
        }
        &[
            (Action::Edit, "edit"),
            (Action::Tick, "tick"),
            (Action::NextTab, "region"),
            (Action::OpenLink, "open"),
            (Action::Back, "back"),
        ]
    }

    pub(crate) fn shows_binding(&self, action: Action) -> bool {
        match action {
            Action::AddStage => {
                self.on_resources() || self.detail.as_ref().is_some_and(|d| d.item.todo.is_some())
            }
            Action::SetStatus if self.file().is_some() || self.repository().is_some() => true,
            Action::Rename | Action::Delete if self.on_resources() => self.detail.is_some(),
            Action::EditNeeds
            | Action::Rename
            | Action::Delete
            | Action::ReorderUp
            | Action::ReorderDown
            | Action::SetStatus => {
                matches!(self.target(), Some(Target::Stage(_))) && self.detail.is_some()
            }
            Action::Tick => self.stage_status().is_some_and(|s| s != StageStatus::Done),
            _ => true,
        }
    }

    pub(crate) fn location(&self) -> Option<ItemLocation> {
        let selection = self
            .rows
            .get(self.cursor)
            .and_then(|r| Some((r.section, r.target.clone()?)));
        Some(ItemLocation {
            id: self.id?,
            selection: selection.or_else(|| self.return_to.clone()),
        })
    }

    pub(crate) fn restore(&mut self, location: ItemLocation) -> Effect {
        *self = Self {
            id: Some(location.id),
            loading: true,
            return_to: location.selection,
            pending: self.pending.take(),
            submitted: std::mem::take(&mut self.submitted),
            rejected: std::mem::take(&mut self.rejected),
            kept_file: self.kept_file.take().filter(|(id, ..)| *id == location.id),
            ..Self::default()
        };
        Effect::LoadItem(location.id)
    }
}

/// Whether `o` shows the file in the terminal: `text/*`, JSON and XML.
fn previews_as_text(media: &str) -> bool {
    let media = media.to_ascii_lowercase();
    media.starts_with("text/") || media == "application/json" || media == "application/xml"
}

/// The short word for a stored type, as the browser's file card says it; a type without one
/// is shown as stored.
fn type_label(media: &str) -> String {
    match media.to_ascii_lowercase().as_str() {
        "application/pdf" => "PDF",
        "image/png" => "PNG",
        "image/jpeg" => "JPEG",
        "image/gif" => "GIF",
        "image/webp" => "WebP",
        "image/svg+xml" => "SVG",
        "text/plain" => "Text",
        "text/markdown" => "Markdown",
        "text/csv" => "CSV",
        "text/html" => "HTML",
        "application/json" => "JSON",
        "application/xml" => "XML",
        "application/zip" => "ZIP",
        "application/gzip" => "gzip",
        "application/msword"
        | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        | "application/vnd.oasis.opendocument.text" => "Document",
        "application/vnd.ms-powerpoint"
        | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        | "application/vnd.oasis.opendocument.presentation"
        | "application/vnd.apple.keynote" => "Presentation",
        "application/vnd.ms-excel"
        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        | "application/vnd.oasis.opendocument.spreadsheet" => "Spreadsheet",
        "application/octet-stream" => "File",
        _ => return media.to_owned(),
    }
    .to_owned()
}

/// A size for people: `812 bytes`, `2.4 MB` (powers of 1000, one decimal below 10).
fn size_label(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} byte{}", if bytes == 1 { "" } else { "s" });
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = "kB";
    for next in ["MB", "GB"] {
        if value.round() < 1000.0 {
            break;
        }
        value /= 1000.0;
        unit = next;
    }
    if value < 9.95 {
        format!("{value:.1} {unit}")
    } else {
        format!("{value:.0} {unit}")
    }
}

/// The words for a work state, as the Item view and the Board's `Selected` panel say them.
pub(crate) fn work_label(status: noted_core::WorkState) -> &'static str {
    match status {
        noted_core::WorkState::NotStarted => "not started",
        noted_core::WorkState::InProgress => "in progress",
        noted_core::WorkState::Blocked => "blocked",
        noted_core::WorkState::Done => "done",
        noted_core::WorkState::Cancelled => "cancelled",
    }
}

/// Handles keys and asynchronous store replies for the item view.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    let result = handle_item(state, msg);
    if state.view == OWNER
        && state.prompt.is_none()
        && state.preview.is_none()
        && state.item.pending.is_none()
        && let Some(i) = state
            .item
            .rejected
            .iter()
            .position(|d| d.pending.source() == state.item.id)
    {
        let draft = state.item.rejected.remove(i);
        state.item.pending = Some(draft.pending);
        state.prompt = Some(draft.prompt);
    }
    result
}

fn handle_item(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    match msg {
        Msg::OpenItem(id) => {
            state.item = ItemState {
                id: Some(*id),
                loading: true,
                pending: state.item.pending.take(),
                submitted: std::mem::take(&mut state.item.submitted),
                rejected: std::mem::take(&mut state.item.rejected),
                kept_file: state.item.kept_file.take().filter(|(kept, ..)| kept == id),
                ..Default::default()
            }
        }
        Msg::Reloaded(_) => {
            if !std::mem::take(&mut state.item.keep_checked) {
                state.item.checked = None;
            }
            let id = state.item.id?;
            let hash = state.shared.index.get(&id).map(|e| e.hash);
            if let Some(detail) = &state.item.detail
                && Some(detail.hash) != hash
            {
                state.item.detail = None;
                let keep = std::mem::take(&mut state.item.keep_message);
                if state.view == OWNER
                    && !keep
                    && !state.shared.message.as_ref().is_some_and(|msg| msg.error)
                {
                    state.shared.message = Some(Message::notice("item changed; reloading"));
                }
            }
            // Even an unchanged item can have new backlinks or locally available blobs.
            rebuild(state);
            state.item.loading = true;
            return Some(vec![Effect::LoadItem(id)]);
        }
        Msg::ItemLoaded(reply) if Some(reply.id) == state.item.id => {
            match &reply.result {
                Ok(detail)
                    if state
                        .shared
                        .index
                        .get(&reply.id)
                        .is_some_and(|e| e.hash == detail.hash)
                        && detail.item.id == reply.id =>
                {
                    state.item.error = None;
                    state.item.loading = false;
                    state.item.detail = Some(detail.clone());
                    rebuild(state);
                }
                Ok(_) if state.item.detail.is_some() => (), // Older than the displayed revision.
                Ok(_) => {
                    let message = "item changed since the index was read";
                    if state.item.error.as_deref() != Some(message) {
                        state.item.error = Some(message.into());
                        return Some(vec![Effect::Reload]);
                    }
                }
                Err(error) if state.item.loading => {
                    state.item.detail = None;
                    state.item.error = Some(error.clone());
                    state.item.loading = false;
                }
                Err(_) => (),
            }
        }
        Msg::Resize { .. } if state.item.detail.is_some() => rebuild(state),
        Msg::BlobOpened { result: Ok(_), .. } if state.view == OWNER => {
            return Some(vec![Effect::LoadItem(state.item.id?)]);
        }
        Msg::ArchiveDone { id, result, .. } if Some(*id) == state.item.id => {
            state.shared.message = Some(match result {
                Ok(warnings) if warnings.is_empty() => Message::info("link archived"),
                Ok(warnings) => Message::info(format!("link archived: {}", warnings.join("; "))),
                Err(e) => Message::error(&e.message),
            });
        }
        Msg::Key(key)
            if key.code == KeyCode::Esc
                && key.modifiers.is_empty()
                && state.git.is_some()
                && state.item.on_resources()
                && !state.item.graph_focus =>
        {
            let job = state.git.as_ref()?;
            return Some(if job.stopping {
                vec![]
            } else {
                vec![Effect::CancelGit(job.id)]
            });
        }
        Msg::Key(key) => return key_action(state, keymap::action(OWNER, *key)?),
        Msg::PromptDone { tag, answer, .. } => match (state.item.pending.take()?, *tag, answer) {
            (Pending::Tags(id, hash, original), "tags", Answer::Text(tags)) => {
                let wanted: std::collections::BTreeSet<_> =
                    tags.split_whitespace().map(str::to_owned).collect();
                let old = original.iter().cloned().collect();
                let request = OpRequest::SetLabels {
                    id,
                    expect: Expect::Hash(hash),
                    add: wanted.difference(&old).cloned().collect(),
                    remove: old.difference(&wanted).cloned().collect(),
                };
                return Some(submit(
                    state,
                    request,
                    Pending::Tags(id, hash, original),
                    Prompt::line(OWNER, "tags", "edit labels (space-separated)", tags),
                ));
            }
            (Pending::Link(mut link), "link_url", Answer::Text(url)) => {
                link.url = url.trim().to_owned();
                state.prompt = Some(link_title_prompt(&link));
                state.item.pending = Some(Pending::Link(link));
            }
            (Pending::Link(mut link), "link_title", Answer::Text(title)) => {
                link.title = title.trim().to_owned();
                let Some(request) = link_request(&link) else {
                    state.shared.message = Some(Message::info("nothing changed"));
                    return Some(vec![]);
                };
                let draft = link_url_prompt(&link);
                return Some(submit(state, request, Pending::Link(link), draft));
            }
            (Pending::Repository(mut repository), "repository_address", Answer::Text(address)) => {
                repository.address = address.trim().to_owned();
                if repository.address.is_empty() {
                    state.shared.message =
                        Some(Message::error("type the address of the repository"));
                    state.prompt = Some(repository_address_prompt(&repository));
                } else if let Err(e) = noted_core::repository::RepoInput::parse(&repository.address)
                    && repository
                        .stored
                        .as_ref()
                        .is_none_or(|s| s.shown != repository.address)
                {
                    state.shared.message = Some(Message::error(e.to_string()));
                    state.prompt = Some(repository_address_prompt(&repository));
                } else {
                    state.prompt = Some(repository_title_prompt(&repository));
                }
                state.item.pending = Some(Pending::Repository(repository));
            }
            (Pending::Repository(mut repository), "repository_title", Answer::Text(title)) => {
                repository.title = title.trim().to_owned();
                let request = match repository_request(&repository) {
                    Ok(Some(request)) => request,
                    Ok(None) => {
                        state.shared.message = Some(Message::info("nothing changed"));
                        return Some(vec![]);
                    }
                    Err(message) => {
                        state.shared.message = Some(Message::error(message));
                        state.prompt = Some(repository_address_prompt(&repository));
                        state.item.pending = Some(Pending::Repository(repository));
                        return Some(vec![]);
                    }
                };
                let draft = repository_address_prompt(&repository);
                return Some(submit(
                    state,
                    request,
                    Pending::Repository(repository),
                    draft,
                ));
            }
            (Pending::File(mut file), "file_path", Answer::Text(path)) => {
                file.path = path.trim().to_owned();
                if file.path.is_empty() {
                    state.shared.message = Some(Message::error("type the path of the file"));
                    state.prompt = Some(file_path_prompt(&file));
                } else {
                    state.prompt = Some(file_title_prompt(&file));
                }
                state.item.pending = Some(Pending::File(file));
            }
            (Pending::File(mut file), "file_title", Answer::Text(title)) => {
                file.title = title.trim().to_owned();
                let request = OpRequest::AttachFile {
                    id: file.item,
                    path: file.path.clone(),
                    title: Some(file.title.clone()).filter(|t| !t.is_empty()),
                    expect: Expect::Hash(file.hash),
                };
                let draft = file_path_prompt(&file);
                return Some(submit(state, request, Pending::File(file), draft));
            }
            (
                Pending::FileTitle(id, hash, resource, old),
                "file_title_edit",
                Answer::Text(text),
            ) => {
                let title = text.trim().to_owned();
                if title.is_empty() {
                    state.shared.message = Some(Message::error("a file needs a title"));
                    state.prompt =
                        Some(Prompt::line(OWNER, "file_title_edit", FILE_TITLE_LABEL, ""));
                    state.item.pending = Some(Pending::FileTitle(id, hash, resource, old));
                    return Some(vec![]);
                }
                if title == old {
                    state.shared.message = Some(Message::info("nothing changed"));
                    return Some(vec![]);
                }
                let request = OpRequest::EditResource {
                    id,
                    resource: resource.clone(),
                    patch: ResourcePatch {
                        url: None,
                        title: Some(Some(title.clone())),
                    },
                    expect: Expect::Hash(hash),
                };
                let draft = Prompt::line(OWNER, "file_title_edit", FILE_TITLE_LABEL, &title);
                return Some(submit(
                    state,
                    request,
                    Pending::FileTitle(id, hash, resource, old),
                    draft,
                ));
            }
            (Pending::SaveFile(_, hash), "file_save", Answer::Text(path)) => {
                let path = path.trim();
                if path.is_empty() {
                    state.shared.message = Some(Message::error("type the path of the copy"));
                    return Some(vec![]);
                }
                return Some(vec![Effect::Job(crate::worker::Job::SaveBlob(
                    hash,
                    std::path::PathBuf::from(path),
                ))]);
            }
            (Pending::UpdateRepository(target), "repository_update", Answer::Yes) => {
                return Some(vec![Effect::Git(Box::new(GitRequest::Update(
                    *target,
                    noted_git::UpdateOptions {
                        to: None,
                        mode: noted_git::Mode::Batch,
                    },
                )))]);
            }
            (Pending::RemoveResource(id, hash, resource), "resource_remove", Answer::Yes) => {
                return Some(op(OpRequest::RemoveResource {
                    id,
                    resource,
                    expect: Expect::Hash(hash),
                }));
            }
            (Pending::Needs(prompt, ids), "needs", Answer::Picked(picked)) => {
                let request = OpRequest::EditStages {
                    id: prompt.item,
                    expect: Expect::Hash(prompt.hash),
                    edit: StagesEdit::SetNeeds {
                        stage: prompt.stage.clone()?,
                        needs: picked
                            .iter()
                            .map(|i| ids.get(*i).map(|(id, _)| id.clone()))
                            .collect::<Option<_>>()?,
                    },
                };
                let draft = Prompt::pick(
                    OWNER,
                    "needs",
                    "choose stage needs",
                    ids.iter().map(|(_, name)| name.clone()).collect(),
                    (0..ids.len()).map(|i| picked.contains(&i)).collect(),
                );
                return Some(submit(state, request, Pending::Needs(prompt, ids), draft));
            }
            (Pending::Cancel(id, hash, cancelled), "cancel", Answer::Yes) => {
                return Some(op(OpRequest::SetCancelled {
                    id,
                    cancelled,
                    expect: Expect::Hash(hash),
                }));
            }
            (Pending::Stage(stage, mut prompt), tag, answer) => {
                let request = answer_stage(stage.clone(), tag, answer)?;
                match (&mut prompt.kind, answer) {
                    (PromptKind::Line { text, cursor }, Answer::Text(value)) => {
                        text.clone_from(value);
                        *cursor = value.chars().count();
                    }
                    (PromptKind::Choice { selected, .. }, Answer::Choice(i)) => *selected = *i,
                    _ => return Some(op(request)),
                }
                return Some(submit(
                    state,
                    request,
                    Pending::Stage(stage, prompt.clone()),
                    prompt,
                ));
            }
            (
                Pending::Workflow {
                    observed,
                    place,
                    choices,
                },
                "workflow",
                Answer::Choice(i),
            ) => {
                let own_stages = *i == choices.len();
                let workflow = if own_stages {
                    None
                } else {
                    Some(choices.get(*i)?.clone())
                };
                ask_title(
                    state,
                    observed,
                    NewItem {
                        kind: Kind::Todo,
                        place,
                        workflow,
                        own_stages,
                        ..Default::default()
                    },
                );
            }
            (Pending::Title { observed, mut new }, "title", Answer::Text(title)) => {
                new.title.clone_from(title);
                return Some(submit(
                    state,
                    OpRequest::Create(observed.clone(), new.clone()),
                    Pending::Title { observed, new },
                    Prompt::line(OWNER, "title", "new item title", title),
                ));
            }
            _ => (),
        },
        Msg::OpDone(done) if done.owner == OWNER => {
            let resource_op = matches!(
                done.request,
                OpRequest::AddResource { .. }
                    | OpRequest::AddRepository { .. }
                    | OpRequest::EditRepository { .. }
                    | OpRequest::AttachFile { .. }
                    | OpRequest::EditResource { .. }
                    | OpRequest::RemoveResource { .. }
            );
            let Some(i) = state
                .item
                .submitted
                .iter()
                .position(|(r, _)| r == &done.request)
            else {
                return resource_op.then(|| resource_done(state, done)).flatten();
            };
            let (_, draft) = state.item.submitted.remove(i);
            // A stale attach has stored the file: `f` again starts from the reloaded item, with
            // the path and the title that were typed.
            let stale_file = matches!(done.request, OpRequest::AttachFile { .. })
                && done.result.as_ref().is_err_and(|e| e.stale);
            if let Pending::File(file) = &draft.pending {
                if stale_file {
                    state.item.kept_file = Some((file.item, file.path.clone(), file.title.clone()));
                } else if done.result.is_ok() {
                    state.item.kept_file = None;
                }
            }
            if done.result.is_err() && !stale_file {
                state.item.rejected.push(draft);
            }
            if resource_op {
                return resource_done(state, done).or(Some(vec![]));
            }
        }
        _ => return None,
    }
    Some(vec![])
}

/// What a finished link op changes in the view: a stale answer reloads the item, a patch that
/// found nothing to write says so, and a new link is selected once the item is read again.
fn resource_done(state: &mut State, done: &crate::app::OpDone) -> Option<Vec<Effect>> {
    match &done.result {
        Err(failed) if failed.stale => {
            state.shared.message = Some(Message::error(
                if matches!(done.request, OpRequest::AttachFile { .. }) {
                    &failed.message
                } else {
                    "changed meanwhile; the item is reloaded"
                },
            ));
            Some(vec![Effect::Reload])
        }
        Ok(ok) => {
            if let Some(rid) = &ok.resource {
                state.item.rows.clear();
                state.item.return_to = Some(("Resources", Target::Resource(rid.clone())));
            }
            if matches!(done.request, OpRequest::EditResource { .. }) && ok.changes.is_empty() {
                state.shared.message =
                    Some(Message::info("nothing written; the link is unchanged"));
            }
            let had_pin = match &done.request {
                OpRequest::EditRepository { resource, .. } => {
                    state.item.detail.as_ref().is_some_and(|d| {
                        d.item
                            .resources
                            .iter()
                            .find(|r| r.id == *resource)
                            .and_then(|r| r.repository())
                            .is_some_and(|r| r.pin.is_some())
                    })
                }
                _ => false,
            };
            if let Some(message) = repository_message(&done.request, ok, had_pin) {
                state.shared.message = Some(message);
                // The reload that the write causes must not replace the message; when nothing
                // was written no reload comes and a later one is not hidden.
                state.item.keep_message = !ok.changes.is_empty();
            }
            None
        }
        Err(_) => None,
    }
}

const FILE_TITLE_LABEL: &str = "file title";

fn file_path_prompt(file: &FilePrompt) -> Prompt {
    Prompt::line(
        OWNER,
        "file_path",
        "path of the file to attach (~ is your home)",
        &file.path,
    )
}

fn file_title_prompt(file: &FilePrompt) -> Prompt {
    Prompt::line(
        OWNER,
        "file_title",
        "file title (empty: the file's name)",
        &file.title,
    )
}

/// The request goes to the worker as a job when it needs the file system, else as an op.
fn submit_effect(request: OpRequest) -> Vec<Effect> {
    match request {
        OpRequest::AttachFile {
            id,
            path,
            title,
            expect,
        } => vec![Effect::Job(crate::worker::Job::AttachFile {
            id,
            path,
            title,
            expect,
        })],
        request => op(request),
    }
}

const REPOSITORY_ADDRESS_LABEL: &str =
    "repository address, #BRANCH allowed (no password or token in the address)";

fn repository_address_prompt(repository: &RepositoryPrompt) -> Prompt {
    Prompt::line(
        OWNER,
        "repository_address",
        REPOSITORY_ADDRESS_LABEL,
        &repository.address,
    )
    .for_address()
}

fn repository_title_prompt(repository: &RepositoryPrompt) -> Prompt {
    let label = match dropped_pin(repository) {
        Some(pin) => format!("repository title (empty: none); the pin {pin} will be dropped"),
        None => "repository title (empty: none)".to_owned(),
    };
    Prompt::line(OWNER, "repository_title", &label, &repository.title)
}

/// The pin that saving would drop: the stored one, when the address or the branch changes.
fn dropped_pin(repository: &RepositoryPrompt) -> Option<String> {
    let pin = repository.stored.as_ref()?.pin.clone()?;
    match repository_request(repository) {
        Ok(Some(OpRequest::EditRepository { patch, .. }))
            if patch.address.is_some() || patch.git_ref.is_some() =>
        {
            Some(pin)
        }
        _ => None,
    }
}

/// The request that the two answers make, `None` when an edit changes nothing, or what is wrong
/// with the address as a sentence. An address that is still the text that was shown is not parsed
/// again: a stored value that fails its check is written back byte for byte unless it is edited.
fn repository_request(repository: &RepositoryPrompt) -> Result<Option<OpRequest>, String> {
    let expect = Expect::Hash(repository.hash);
    let title = Some(repository.title.clone()).filter(|t| !t.is_empty());
    let Some(stored) = &repository.stored else {
        let input = RepoInput::parse(&repository.address).map_err(|e| e.to_string())?;
        return Ok(Some(OpRequest::AddRepository {
            id: repository.item,
            input,
            title,
            expect,
        }));
    };
    let mut patch = RepositoryPatch::default();
    if repository.address != stored.shown {
        let input = RepoInput::parse(&repository.address).map_err(|e| e.to_string())?;
        patch.address = (input.address != stored.address).then_some(input.address);
        patch.git_ref = (input.git_ref != stored.git_ref).then_some(input.git_ref);
    }
    if title != stored.title {
        patch.title = Some(title);
    }
    if patch == RepositoryPatch::default() {
        return Ok(None);
    }
    Ok(Some(OpRequest::EditRepository {
        id: repository.item,
        resource: stored.id.clone(),
        patch,
        expect,
    }))
}

/// The message of a repository op that worked; an `http` address ends it with `HTTP_NOTICE`.
fn repository_message(
    request: &OpRequest,
    ok: &crate::app::OpOk,
    had_pin: bool,
) -> Option<Message> {
    let (done, address) = match request {
        OpRequest::AddRepository { input, .. } => ("repository added", Some(&input.address)),
        OpRequest::EditRepository { patch, .. } if ok.changes.is_empty() => {
            return Some(Message::info(
                "nothing written; the repository is unchanged",
            ));
        }
        OpRequest::EditRepository { patch, .. } => ("repository changed", patch.address.as_ref()),
        _ => return None,
    };
    let mut done = done.to_owned();
    if let OpRequest::EditRepository { patch, .. } = request
        && (patch.address.is_some() || patch.git_ref.is_some())
        && had_pin
    {
        done.push_str("; the pin was dropped; noted repo update pins again");
    }
    let http = address.is_some_and(|a| check_address(a) == Ok(AddressKind::Http));
    Some(Message::info(if http {
        format!("{done}; {HTTP_NOTICE}")
    } else {
        done
    }))
}

fn link_title_prompt(link: &LinkPrompt) -> Prompt {
    Prompt::line(OWNER, "link_title", "link title (empty: none)", &link.title)
}

fn link_url_prompt(link: &LinkPrompt) -> Prompt {
    let label = if link.archived {
        "link address (a new address drops the archive; the stored copy is kept)"
    } else {
        "link address"
    };
    Prompt::line(OWNER, "link_url", label, &link.url).for_address()
}

/// The request that the two answers make, or `None` when an edit changes nothing.
fn link_request(link: &LinkPrompt) -> Option<OpRequest> {
    let expect = Expect::Hash(link.hash);
    let title = Some(link.title.clone()).filter(|t| !t.is_empty());
    let Some((resource, url, old_title)) = &link.resource else {
        return Some(OpRequest::AddResource {
            id: link.item,
            new: NewResource {
                url: link.url.clone(),
                title,
                note: None,
            },
            expect,
        });
    };
    let patch = ResourcePatch {
        url: (&link.url != url).then(|| link.url.clone()),
        title: (&title != old_title).then_some(title),
    };
    if patch == ResourcePatch::default() {
        return None;
    }
    Some(OpRequest::EditResource {
        id: link.item,
        resource: resource.clone(),
        patch,
        expect,
    })
}

fn op(request: OpRequest) -> Vec<Effect> {
    vec![Effect::Op {
        owner: OWNER,
        request: Box::new(request),
    }]
}

fn submit(state: &mut State, request: OpRequest, pending: Pending, draft: Prompt) -> Vec<Effect> {
    state.item.submitted.push((
        request.clone(),
        Draft {
            pending,
            prompt: draft,
        },
    ));
    submit_effect(request)
}

fn ask_title(state: &mut State, observed: ObservedIndex, new: NewItem) {
    state.item.pending = Some(Pending::Title { observed, new });
    state.prompt = Some(Prompt::line(OWNER, "title", "new item title", ""));
}

/// `c`, `u` and `s` on a repository row. The target is the repository as drawn, with the item's
/// hash; the worker reads no item. `u` asks first.
fn git_key(state: &mut State, kind: GitKind) -> Option<Vec<Effect>> {
    let detail = state.item.detail.as_ref()?;
    let resource = state.item.repository()?;
    let stored = resource.repository()?;
    if stored.kind().is_err() {
        state.shared.message = Some(Message::notice(
            "this address fails its check, so git is not run; r edits the address",
        ));
        return Some(vec![]);
    }
    if state.git.is_some() {
        state.shared.message = Some(Message::notice("git is busy (Esc stops it)"));
        return Some(vec![]);
    }
    let target = noted_git::Target {
        item: detail.item.id,
        rid: resource.id.clone(),
        address: stored.address.to_owned(),
        git_ref: stored.git_ref.map(str::to_owned),
        pin: stored.pin.map(str::to_owned),
        hash: detail.hash,
    };
    Some(match kind {
        GitKind::Clone => vec![Effect::Git(Box::new(GitRequest::Clone(
            target,
            noted_git::CloneOptions {
                depth: None,
                max_bytes: None,
                mode: noted_git::Mode::Batch,
            },
        )))],
        GitKind::Status => vec![Effect::Git(Box::new(GitRequest::Status(target)))],
        GitKind::Update => {
            let reference = target
                .git_ref
                .as_deref()
                .map(printable)
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| "HEAD".to_owned());
            state.prompt = Some(Prompt::confirm(
                OWNER,
                "repository_update",
                &format!("fetch {reference} and pin its tip?"),
            ));
            state.item.pending = Some(Pending::UpdateRepository(Box::new(target)));
            vec![]
        }
    })
}

/// What a finished git job says and asks for. A clone or update that finished (whatever it
/// answered) asks for a reload, so that the snapshot's `clone_dirs` shows the clone; the message
/// is kept over the reload only where the item changes with it (a pin written, or a stale write).
pub(crate) fn git_done(state: &mut State, job: Running, answer: &GitAnswer) -> Vec<Effect> {
    let mut effects = Vec::new();
    if job.kind != GitKind::Status {
        effects.push(Effect::Reload);
    }
    match answer.result() {
        Ok(report) => {
            let read = answer.state().or(match report {
                noted_git::GitReport::State(read) => Some(read),
                _ => None,
            });
            if let Some(read) = read {
                state.item.checked = Some(Checked {
                    item: job.item,
                    rid: job.rid.clone(),
                    address: job.address.clone(),
                    git_ref: job.git_ref.clone(),
                    pin: noted_pin_after(report, &job),
                    state: read.clone(),
                });
                state.item.keep_checked = !effects.is_empty();
            }
            state.item.keep_message = wrote_pin(report) && drawn_as_started(state, &job);
            state.shared.message = Some(Message::info(printable(&report_sentence(report, &job))));
        }
        Err(failure) => {
            let stale = matches!(failure, noted_git::GitFailure::Stale);
            if stale && job.kind == GitKind::Status {
                effects.push(Effect::Reload);
            }
            state.item.keep_message = stale && drawn_as_started(state, &job);
            let sentence = printable(&failure_sentence(job.kind, failure));
            state.shared.message = Some(if matches!(failure, noted_git::GitFailure::Stopped) {
                Message::notice(sentence)
            } else {
                Message::error(sentence)
            });
        }
    }
    effects
}

/// Whether the item on screen is still the revision the job started from. The write of the pin
/// reaches the view as a reload that may come before the answer; then it has been shown and
/// there is no later reload that would need the sentence kept.
fn drawn_as_started(state: &State, job: &Running) -> bool {
    state.item.id == Some(job.item)
        && state
            .item
            .detail
            .as_ref()
            .is_some_and(|detail| detail.hash == job.hash)
}

/// The pin that the stored item holds once the job's report is applied.
fn noted_pin_after(report: &noted_git::GitReport, job: &Running) -> Option<String> {
    crate::gitjob::pinned_commit(report).or_else(|| job.pin.clone())
}

fn key_action(state: &mut State, action: Action) -> Option<Vec<Effect>> {
    // `g` adds a repository on the Resources panel and goes to the first row everywhere else.
    let action = match action {
        Action::AddRepository if !state.item.on_resources() || state.item.graph_focus => {
            Action::First
        }
        action => action,
    };
    // `c`, `u` and `s` mean git on a repository row and keep their other meanings elsewhere:
    // `c` never cancels or reopens the todo from a repository row, and `u` is sync on any other.
    if state.item.repository().is_some() {
        match action {
            Action::CancelReopen => return git_key(state, GitKind::Clone),
            Action::UpdateRepository => return git_key(state, GitKind::Update),
            Action::SetStatus => return git_key(state, GitKind::Status),
            _ => (),
        }
    } else if action == Action::UpdateRepository {
        if state.shared.sync == crate::app::SyncIndicator::NoRemote {
            state.shared.message = Some(Message::notice("this store has no remote"));
            return Some(vec![]);
        }
        return Some(vec![Effect::Job(crate::worker::Job::Sync)]);
    }
    let graph_focus = state.item.graph_focus;
    let has_graph = graph_layout(state).is_some();
    let item = &mut state.item;
    let detail = item.detail.as_ref()?;
    let id = detail.item.id;
    match action {
        Action::Down
        | Action::Up
        | Action::First
        | Action::Last
        | Action::Collapse
        | Action::Expand
            if graph_focus =>
        {
            if let Some(stage) = graph_walk(state, action) {
                select_stage(state, stage);
            }
        }
        Action::Collapse | Action::Expand => return None,
        Action::NextTab if !graph_focus && has_graph => item.graph_focus = true,
        Action::PrevTab if graph_focus => item.graph_focus = false,
        Action::Down
        | Action::Up
        | Action::First
        | Action::Last
        | Action::NextTab
        | Action::PrevTab => {
            item.graph_focus = false;
            if let Some(i) = item.next_row(action) {
                item.cursor = i;
                rebuild(state);
            }
        }
        Action::AddChild => ask_title(
            state,
            ObservedIndex(state.shared.index.clone()),
            NewItem {
                kind: Kind::Note,
                place: Placement::Last(Some(id)),
                ..Default::default()
            },
        ),
        Action::AddTodo | Action::AddChildTodo => {
            let choices: Vec<_> = state
                .shared
                .workflows
                .iter()
                .map(|(slug, _)| slug.clone())
                .collect();
            let selected = choices
                .iter()
                .position(|slug| slug == &state.shared.default_workflow)
                .unwrap_or_default();
            let mut labels = choices.clone();
            labels.push(OWN_STAGES.to_owned());
            state.prompt = Some(Prompt::choice(
                OWNER,
                "workflow",
                "choose a workflow",
                labels,
                selected,
            ));
            item.pending = Some(Pending::Workflow {
                observed: ObservedIndex(state.shared.index.clone()),
                place: if action == Action::AddChildTodo {
                    Placement::Last(Some(id))
                } else {
                    Placement::After(id)
                },
                choices,
            });
        }
        Action::Edit => {
            use crate::app::TextTarget;
            let target = match item.target() {
                Some(Target::Relation(_) | Target::Overflow | Target::EmptyResources) => {
                    return None;
                }
                Some(Target::Stage(stage)) => Some(TextTarget::StageNote {
                    id,
                    stage: stage.clone(),
                }),
                Some(Target::Resource(resource) | Target::Copy(resource, _)) => {
                    Some(TextTarget::ResourceNote {
                        id,
                        resource: resource.clone(),
                    })
                }
                _ => None,
            };
            if let Some(target) = target {
                return Some(vec![Effect::Msg(Box::new(Msg::OpenText {
                    target: Box::new(target),
                    hash: detail.hash,
                }))]);
            }
            return Some(vec![Effect::Msg(Box::new(Msg::OpenEditor(
                id,
                detail.hash,
            )))]);
        }
        Action::ExternalEdit => return Some(vec![Effect::Edit(id, detail.hash)]),
        Action::CancelReopen => {
            let cancel = detail.item.todo.as_ref()?.state != noted_core::TodoState::Cancelled;
            item.pending = Some(Pending::Cancel(id, detail.hash, cancel));
            state.prompt = Some(Prompt::confirm(
                OWNER,
                "cancel",
                if cancel {
                    "cancel this todo?"
                } else {
                    "reopen this todo?"
                },
            ));
        }
        Action::EditTags => {
            item.pending = Some(Pending::Tags(id, detail.hash, detail.item.tags.clone()));
            state.prompt = Some(Prompt::line(
                OWNER,
                "tags",
                "edit labels (space-separated)",
                &detail.item.tags.join(" "),
            ));
        }
        Action::AddStage if item.on_resources() => {
            let link = LinkPrompt {
                item: id,
                hash: detail.hash,
                resource: None,
                archived: false,
                url: String::new(),
                title: String::new(),
            };
            state.prompt = Some(link_url_prompt(&link));
            item.pending = Some(Pending::Link(link));
        }
        Action::AddRepository if item.on_resources() => {
            let repository = RepositoryPrompt {
                item: id,
                hash: detail.hash,
                stored: None,
                address: String::new(),
                title: String::new(),
            };
            state.prompt = Some(repository_address_prompt(&repository));
            item.pending = Some(Pending::Repository(repository));
        }
        Action::CopyPath => {
            let path = item.clone_path(&state.shared)?;
            state.shared.message = Some(Message::info("copied the path of the clone"));
            return Some(vec![Effect::Copy(path.display().to_string())]);
        }
        Action::AttachFile if item.on_resources() => {
            let (path, title) = match item.kept_file.take() {
                Some((kept, path, title)) if kept == id => (path, title),
                _ => Default::default(),
            };
            let file = FilePrompt {
                item: id,
                hash: detail.hash,
                path,
                title,
            };
            state.prompt = Some(file_path_prompt(&file));
            item.pending = Some(Pending::File(file));
        }
        Action::OpenFile => {
            let (blob, media, _) = item.described_file()?;
            // Not offered for another type: `o` says "s saves a copy" for it.
            crate::worker::viewer_extension(media)?;
            return Some(vec![Effect::OpenFile(blob)]);
        }
        Action::SetStatus if item.file().is_some() => {
            let (blob, _, _) = item.described_file()?;
            let held = item.file()?.1;
            let name = held
                .and_then(|f| f.file_name.as_deref())
                .or(item.resource().and_then(|r| r.title.as_deref()));
            let name = noted_core::ops::clean_file_name(name.unwrap_or("file"));
            state.prompt = Some(Prompt::line(
                OWNER,
                "file_save",
                "save a copy as (a new file)",
                &format!("./{name}"),
            ));
            item.pending = Some(Pending::SaveFile(id, blob));
        }
        Action::Rename if item.on_resources() => {
            let resource = item.resource()?;
            if let Some(stored) = resource.repository() {
                let shown = shown_address(&stored);
                let repository = RepositoryPrompt {
                    item: id,
                    hash: detail.hash,
                    stored: Some(StoredRepository {
                        id: resource.id.clone(),
                        shown: shown.clone(),
                        address: stored.address.to_owned(),
                        git_ref: stored.git_ref.map(str::to_owned),
                        pin: stored
                            .pin
                            .map(|p| printable(p).chars().take(7).collect::<String>())
                            .filter(|p| !p.is_empty()),
                        title: resource.title.clone(),
                    }),
                    address: shown,
                    title: resource.title.clone().unwrap_or_default(),
                };
                state.prompt = Some(repository_address_prompt(&repository));
                item.pending = Some(Pending::Repository(repository));
                return Some(vec![]);
            }
            if resource.file.is_some() {
                let title = resource.title.clone().unwrap_or_default();
                state.prompt = Some(Prompt::line(
                    OWNER,
                    "file_title_edit",
                    FILE_TITLE_LABEL,
                    &title,
                ));
                item.pending = Some(Pending::FileTitle(
                    id,
                    detail.hash,
                    resource.id.clone(),
                    title,
                ));
                return Some(vec![]);
            }
            let link = LinkPrompt {
                item: id,
                hash: detail.hash,
                resource: Some((
                    resource.id.clone(),
                    resource.url.clone(),
                    resource.title.clone(),
                )),
                archived: resource.archive.is_some(),
                url: resource.url.clone(),
                title: resource.title.clone().unwrap_or_default(),
            };
            state.prompt = Some(link_url_prompt(&link));
            item.pending = Some(Pending::Link(link));
        }
        Action::Delete if item.on_resources() => {
            let resource = item.resource()?;
            let name = resource.title.as_deref().unwrap_or(&resource.url);
            let question = if let Some(repository) = resource.repository() {
                let name = repository_name(resource, &repository);
                format!("remove repository {name}? A clone on a device stays there.")
            } else if resource.file.is_some() {
                format!("remove file {name}? The file stays in the store.")
            } else {
                format!("remove link {name}?")
            };
            item.pending = Some(Pending::RemoveResource(
                id,
                detail.hash,
                resource.id.clone(),
            ));
            state.prompt = Some(Prompt::confirm(OWNER, "resource_remove", &question));
        }
        Action::CopyLink => {
            if let Some(resource) = item.repository() {
                let command = resource.repository()?.clone_command(&id, &resource.id)?;
                state.shared.message = Some(Message::info("copied the clone command"));
                return Some(vec![Effect::Copy(command)]);
            }
            return Some(vec![Effect::Copy(format!("noted:{id}"))]);
        }
        Action::Archive => {
            let resource = item.resource().filter(|r| r.kind() == ResourceKind::Link)?;
            let rid = &resource.id;
            return Some(vec![Effect::Job(crate::worker::Job::Archive {
                id,
                resource: rid.clone(),
                expect: Expect::Hash(detail.hash),
            })]);
        }
        Action::Open | Action::OpenLink => {
            let effect = match item.target()? {
                Target::Overflow if action == Action::Open => {
                    item.cursor = item
                        .rows
                        .iter()
                        .position(|r| r.section == "Children" && r.target.is_some())?;
                    rebuild(state);
                    return Some(vec![]);
                }
                Target::Relation(id) | Target::Item(id) | Target::Backlink(id)
                    if state.shared.index.get(id).is_some() =>
                {
                    Effect::Msg(Box::new(Msg::OpenItem(*id)))
                }
                Target::Url(url) => Effect::OpenUrl(url.clone()),
                Target::Resource(rid) => {
                    let resource = detail.item.resource(rid)?;
                    if resource.kind() == ResourceKind::Repository {
                        return None;
                    }
                    if resource.file.is_some() {
                        let (blob, media, size) = item.described_file()?;
                        if previews_as_text(media) {
                            return Some(vec![Effect::OpenBlob(blob)]);
                        }
                        let kind = type_label(media);
                        let message = if crate::worker::viewer_extension(media).is_some() {
                            format!("{kind}, {}: O opens it, s saves a copy", size_label(size))
                        } else {
                            format!("{kind}, {}: s saves a copy", size_label(size))
                        };
                        state.shared.message = Some(Message::info(message));
                        return Some(vec![]);
                    }
                    Effect::OpenUrl(resource.url.clone())
                }
                Target::Copy(_, hash) => Effect::OpenBlob(*hash),
                _ => return None,
            };
            return Some(vec![effect]);
        }
        _ => return stage_action(state, action),
    }
    Some(vec![])
}

fn stage_action(state: &mut State, action: Action) -> Option<Vec<Effect>> {
    let detail = state.item.detail.as_ref()?;
    let stages = &detail.item.todo.as_ref()?.stages;
    let stage = match state.item.target() {
        Some(Target::Stage(id)) => stages.iter().position(|s| &s.id == id),
        _ => None,
    };
    let id = detail.item.id;
    let expect = Expect::Hash(detail.hash);
    let prompt = match action {
        Action::EditNeeds => {
            let current = &stages[stage?];
            let others: Vec<_> = stages.iter().filter(|s| s.id != current.id).collect();
            let needs = noted_core::graph::effective_needs(detail.item.todo.as_ref()?, &current.id);
            state.prompt = Some(Prompt::pick(
                OWNER,
                "needs",
                "choose stage needs",
                others.iter().map(|s| s.name.clone()).collect(),
                others
                    .iter()
                    .map(|s| needs.contains(&s.id.as_str()))
                    .collect(),
            ));
            state.item.pending = Some(Pending::Needs(
                StagePrompt {
                    item: id,
                    hash: detail.hash,
                    stage: Some(current.id.clone()),
                },
                others
                    .iter()
                    .map(|s| (s.id.clone(), s.name.clone()))
                    .collect(),
            ));
            return Some(vec![]);
        }
        Action::AddStage => Prompt::line(OWNER, "add", "new stage name", ""),
        Action::Rename => Prompt::line(OWNER, "rename", "rename stage", &stages[stage?].name),
        Action::Delete => Prompt::confirm(
            OWNER,
            "remove",
            &format!("remove stage {}?", stages[stage?].name),
        ),
        Action::SetStatus => {
            let current = stages[stage?].status;
            Prompt::choice(
                OWNER,
                "status",
                "stage status",
                StageStatus::ALL.iter().map(ToString::to_string).collect(),
                StageStatus::ALL.iter().position(|s| *s == current)?,
            )
        }
        Action::Tick => {
            if stages[stage?].status == StageStatus::Done {
                return Some(vec![]);
            }
            return Some(op(OpRequest::SetStage {
                id,
                stage: stages[stage?].id.clone(),
                status: StageStatus::Done,
                expect,
            }));
        }
        Action::ReorderUp | Action::ReorderDown => {
            let i = stage?;
            let to = if action == Action::ReorderUp {
                i.saturating_sub(1)
            } else {
                (i + 1).min(stages.len() - 1)
            };
            if i == to {
                return Some(vec![]);
            }
            return Some(op(OpRequest::EditStages {
                id,
                expect,
                edit: StagesEdit::Move {
                    stage: stages[i].id.clone(),
                    to,
                },
            }));
        }
        _ => return None,
    };
    state.item.pending = Some(Pending::Stage(
        StagePrompt {
            item: id,
            hash: detail.hash,
            stage: stage.map(|i| stages[i].id.clone()),
        },
        prompt.clone(),
    ));
    state.prompt = Some(prompt);
    Some(vec![])
}

fn answer_stage(pending: StagePrompt, tag: &str, answer: &Answer) -> Option<OpRequest> {
    let id = pending.item;
    let expect = Expect::Hash(pending.hash);
    let stage = pending.stage;
    let edit = match (tag, answer) {
        ("add", Answer::Text(name)) => StagesEdit::Add {
            name: name.clone(),
            after: stage,
        },
        ("rename", Answer::Text(name)) => StagesEdit::Rename {
            stage: stage?,
            name: name.clone(),
        },
        ("remove", Answer::Yes) => StagesEdit::Remove { stage: stage? },
        ("status", Answer::Choice(i)) => {
            return Some(OpRequest::SetStage {
                id,
                expect,
                stage: stage?,
                status: *StageStatus::ALL.get(*i)?,
            });
        }
        _ => return None,
    };
    Some(OpRequest::EditStages { id, expect, edit })
}

/// The layout that the Stages panel draws, with the selected stage; the one rule by which keys
/// and draw agree on the graph. Only where the wide layout draws a graph (the rows say so) and
/// the cursor is on a stage; the compact layout keeps v1.2's list.
fn graph_layout(state: &State) -> Option<(noted_core::graph::Layout, usize)> {
    if !is_wide(state) || !state.item.rows.iter().any(|r| r.part == Part::Graph) {
        return None;
    }
    let detail = state.item.detail.as_ref()?;
    let todo = detail.item.todo.as_ref()?;
    let Some(Target::Stage(id)) = state.item.target() else {
        return None;
    };
    let stage = todo.stages.iter().position(|s| &s.id == id)?;
    let links = noted_core::graph::tracker_links(&state.shared.index, &detail.item.id);
    let layout =
        noted_core::graph::layout(&todo.stages, links.parent.is_some(), links.child_count)?;
    layout.position(stage)?;
    Some((layout, stage))
}

/// The stage that a graph key walks to from the selected one.
fn graph_walk(state: &State, action: Action) -> Option<usize> {
    let (layout, stage) = graph_layout(state)?;
    crate::widgets::graph::walk(&layout, stage, action)
}

/// The line of the graph that holds the selected stage.
fn graph_node_row(state: &State) -> Option<usize> {
    let (layout, stage) = graph_layout(state)?;
    layout.position(stage).map(|(_, row)| row)
}

/// Moves the cursor to the row of a stage.
fn select_stage(state: &mut State, stage: usize) -> Option<()> {
    let id = state
        .item
        .detail
        .as_ref()?
        .item
        .todo
        .as_ref()?
        .stages
        .get(stage)?
        .id
        .clone();
    let target = Target::Stage(id);
    state.item.cursor = state
        .item
        .rows
        .iter()
        .position(|r| r.target.as_ref() == Some(&target))?;
    rebuild(state);
    Some(())
}

fn rebuild(state: &mut State) {
    let Some(detail) = &state.item.detail else {
        return;
    };
    let theme = &state.shared.theme;
    let needs_key = Some((detail.hash, theme.ascii));
    if state.item.needs_key != needs_key {
        state.item.needs = detail
            .item
            .todo
            .as_ref()
            .filter(|t| t.stages.iter().any(|s| !s.needs.is_empty()))
            .map(|todo| {
                (0..todo.stages.len())
                    .map(|i| crate::widgets::graph::needs_suffix(todo, i, theme))
                    .collect()
            })
            .unwrap_or_default();
        state.item.needs_key = needs_key;
    }
    let (width, side) = if state.shared.size.0 == 0 {
        (80, 80)
    } else {
        widths(state, crate::app::body_area(state))
    };
    // Navigation needs the physical rows, not their syntax. Only the draw spends the
    // page budget, with a deadline in the live terminal.
    let mut budget = noted_highlight::Budget::bytes(0);
    let rows = rows(state, detail, (width, side), &mut budget);
    let cursor = selected_row(&state.item, &rows);
    state.item.return_to = None;
    state.item.rows = rows;
    state.item.cursor = cursor;
    // The focus falls back to the list when the graph is no longer drawn (a resize, an edit that
    // removed the last edge) or the cursor left the stages.
    if state.item.graph_focus && graph_layout(state).is_none() {
        state.item.graph_focus = false;
    }
}

/// Whether the two-column layout is drawn (§9 "Item"); the compact one is v1.2's.
fn is_wide(state: &State) -> bool {
    state.shared.class() != SizeClass::Compact
}

/// The two columns of the wide layout: Stages and Body on the left (58 %), the rest on the right.
fn columns(state: &State, area: Rect) -> (Rect, Rect) {
    if !is_wide(state) {
        return (area, area);
    }
    let left = Rect {
        width: area.width * 58 / 100,
        ..area
    };
    let right = Rect {
        x: area.x + left.width,
        width: area.width - left.width,
        ..area
    };
    (left, right)
}

/// The text widths of the left and of the right panels; one rule for the rows and the draw.
fn widths(state: &State, area: Rect) -> (u16, u16) {
    let (left, right) = columns(state, area);
    (
        Panel::inner(left).width.max(1),
        Panel::inner(right).width.max(1),
    )
}

/// The panels of the left column; the others are on the right.
const LEFT: [&str; 2] = ["Stages", "Body"];

fn selected_row(item: &ItemState, rows: &[Row]) -> usize {
    let old = item
        .rows
        .get(item.cursor)
        .and_then(|row| Some((row.section, row.target.as_ref()?)))
        .or_else(|| {
            item.return_to
                .as_ref()
                .map(|(section, target)| (*section, target))
        });
    rows.iter()
        .position(|r| {
            old.is_some_and(|(section, target)| {
                r.section == section && r.target.as_ref() == Some(target)
            })
        })
        .or_else(|| {
            rows.iter()
                .position(|r| matches!(r.target, Some(Target::Stage(_))))
        })
        .or_else(|| rows.iter().position(|r| r.target.is_some()))
        .unwrap_or_default()
}

fn rows(
    state: &State,
    detail: &ItemDetail,
    (width, side): (u16, u16),
    budget: &mut noted_highlight::Budget,
) -> Vec<Row> {
    let wide = is_wide(state);
    let item = &detail.item;
    let index = &state.shared.index;
    let theme = &state.shared.theme;
    let title = |id: &ItemId| {
        index
            .get(id)
            .map(|e| e.title.clone())
            .unwrap_or_else(|| format!("broken link: noted:{id}"))
    };
    let mut rows = Vec::new();
    let part = std::cell::Cell::new(Part::Text);
    let mut push = |section, target: Option<Target>, line| {
        rows.push(Row {
            section,
            target,
            line,
            part: part.get(),
        })
    };
    push(
        "header",
        None,
        Line::styled(theme.truncate(&item.title, width.into()), theme.selected()),
    );
    let ancestors = index.ancestors(&item.id);
    let root = ancestors.first().unwrap_or(&item.id);
    let lost = index
        .lost()
        .contains(root)
        .then_some("Lost and found".to_owned());
    let path = lost
        .into_iter()
        .chain(ancestors.iter().map(title))
        .collect::<Vec<_>>()
        .join(" / ");
    if !wide {
        let mut metadata = Vec::new();
        let mut line = Line::default();
        if let Some(entry) = index.get(&item.id)
            && let Some(status) = noted_core::work_state(entry)
        {
            line.push_span(theme.todo(status));
            line.push_span(format!(" {}", work_label(status)));
        }
        if !path.is_empty() {
            metadata.push(Line::from(path.clone()));
        }
        if let Some(d) = item.todo.as_ref().and_then(|t| t.due) {
            metadata.push(Line::from(format!("due {d}")));
        }
        if !item.tags.is_empty() {
            let mut labels = Line::default();
            for tag in &item.tags {
                if !labels.spans.is_empty() {
                    labels.push_span(" ");
                }
                labels.push_span(Span::styled(
                    format!("#{tag}"),
                    theme.label(state.shared.config.labels.get(tag)),
                ));
            }
            metadata.push(labels);
        }
        if let Some(w) = item.todo.as_ref().and_then(|t| t.workflow.as_ref()) {
            metadata.push(Line::from(w.clone()));
        }
        metadata.push(Line::from(
            state
                .shared
                .zone
                .to_datetime(item.updated)
                .strftime("%Y-%m-%d %H:%M")
                .to_string(),
        ));
        for part in metadata {
            if line.width() > 0 {
                if line.width() + Line::from(theme.separator()).width() + part.width()
                    > usize::from(width)
                {
                    push("header", None, line.style(theme.dim()));
                    line = Line::default();
                } else {
                    line.push_span(theme.separator());
                }
            }
            let mut wrapped = crate::theme::wrap(&part, width).into_iter().peekable();
            while let Some(part) = wrapped.next() {
                line.spans.extend(part.spans);
                if wrapped.peek().is_some() {
                    push("header", None, std::mem::take(&mut line).style(theme.dim()));
                }
            }
        }
        push("header", None, line.style(theme.dim()));
    }
    if let Some(todo) = &item.todo {
        use crate::widgets::graph::{draw_graph_in, relation};
        use noted_core::graph::{self, Node};
        let links = graph::tracker_links(index, &item.id);
        let selected = state.item.target();
        let selected_node = match selected {
            Some(Target::Relation(id)) if links.parent.is_some_and(|e| e.id == *id) => {
                Some(Node::Parent)
            }
            Some(Target::Relation(id)) => links
                .children
                .iter()
                .position(|e| e.id == *id)
                .map(Node::Child),
            Some(Target::Overflow) => {
                Some(Node::MoreChildren(links.child_count - links.children.len()))
            }
            Some(Target::Stage(id)) => todo
                .stages
                .iter()
                .position(|s| s.id == *id)
                .map(Node::Stage),
            _ => None,
        };
        let content_width = width.saturating_sub(2);
        let curved = state.shared.class() != crate::app::SizeClass::Compact;
        if todo.stages.is_empty() && links.parent.is_none() && links.child_count == 0 {
            push(
                "Stages",
                Some(Target::EmptyStages),
                Line::styled(
                    if theme.ascii {
                        "No stages - a adds one"
                    } else {
                        "No stages · a adds one"
                    },
                    theme.dim(),
                ),
            );
        }
        if links.parent.is_some()
            || links.child_count > 0
            || state.item.needs.iter().any(Option::is_some)
        {
            if let Some(layout) =
                graph::layout(&todo.stages, links.parent.is_some(), links.child_count)
            {
                let mut graph_drawn = false;
                if (!layout.edges.is_empty() || !layout.link_edges.is_empty())
                    && let Some(lines) = draw_graph_in(
                        todo,
                        &links,
                        &layout,
                        selected_node,
                        theme,
                        content_width,
                        curved,
                    )
                {
                    part.set(Part::Graph);
                    for line in lines {
                        push("Stages", None, line);
                    }
                    part.set(Part::Text);
                    graph_drawn = true;
                }
                for edge in layout.edges.iter().filter(|e| e.broken) {
                    push(
                        "Stages",
                        None,
                        Line::styled(
                            format!(
                                "Cycle: {} needs {}",
                                todo.stages[edge.to].name, todo.stages[edge.from].name
                            ),
                            theme.dim(),
                        ),
                    );
                }
                if graph_drawn {
                    push("Stages", None, Line::default());
                }
            } else {
                for line in crate::theme::wrap(
                    &Line::styled(
                        "Too many dependencies to draw; the list shows them all.",
                        theme.dim(),
                    ),
                    content_width,
                ) {
                    push("Stages", None, line);
                }
            }
        }
        let mut wrapped = |target: Target, line: Line<'static>| {
            let mut first = Some(target);
            for line in crate::theme::wrap(&line, content_width) {
                push("Stages", first.take(), line);
            }
        };
        for child in &links.children {
            wrapped(
                Target::Relation(child.id),
                Line::from(relation("Child", child)),
            );
        }
        let hidden = links.child_count - links.children.len();
        if hidden > 0 {
            wrapped(
                Target::Overflow,
                Line::from(format!("+{hidden} more children")),
            );
        }
        for (i, stage) in todo.stages.iter().enumerate() {
            let mut line = Line::styled(
                format!(
                    "{} {}  {}",
                    theme.stage(stage.status),
                    stage.name,
                    stage.status.to_string().replace('_', " ")
                ),
                theme.status(stage.status),
            );
            let suffix = if state.item.needs_key == Some((detail.hash, theme.ascii)) {
                state.item.needs.get(i).cloned().flatten()
            } else {
                crate::widgets::graph::needs_suffix(todo, i, theme)
            };
            if let Some(suffix) = suffix {
                line.push_span(suffix);
            }
            let target = Target::Stage(stage.id.clone());
            let mut first = Some(target.clone());
            for line in crate::theme::wrap(&line, content_width) {
                push("Stages", first.take(), line);
            }
            if let Some(note) = &stage.note {
                if selected == Some(&target) {
                    for line in
                        crate::widgets::markdown::render(note, index, theme, content_width, budget)
                    {
                        push("Stages", None, line);
                    }
                } else if let Some(first) = note.lines().next() {
                    push(
                        "Stages",
                        None,
                        theme.detail(theme.truncate(
                            &if note.lines().nth(1).is_some() {
                                format!("{first} {}", theme.ellipsis())
                            } else {
                                first.into()
                            },
                            content_width.saturating_sub(4).into(),
                        )),
                    );
                }
            }
        }
        if let Some(parent) = links.parent {
            let mut first = Some(Target::Relation(parent.id));
            for line in crate::theme::wrap(&Line::from(relation("Parent", parent)), content_width) {
                push("Stages", first.take(), line);
            }
        }
    }
    if !item.body.is_empty() {
        for (n, line) in crate::widgets::markdown::render(
            &item.body,
            index,
            theme,
            width.saturating_sub(2),
            budget,
        )
        .into_iter()
        .enumerate()
        {
            push("Body", Some(Target::Body(n)), line);
        }
    }
    let related_row = |id: &ItemId, backlink: bool| {
        if let Some(entry) = index.get(id) {
            let mut line = Line::default();
            if backlink {
                line.push_span(Span::styled("from ", theme.dim()));
            }
            line.push_span(theme.glyph(entry));
            let progress = if entry.todo.is_some() {
                entry.progress
            } else {
                index.rollup(id)
            };
            let count = if progress.is_empty() {
                String::new()
            } else {
                format!(
                    " {} {}",
                    progress::bar(progress, progress::CELLS, theme),
                    progress::label(progress)
                )
            };
            let room = usize::from(width)
                .saturating_sub(3 + line.width() + Line::from(count.as_str()).width());
            line.push_span(Span::styled(
                format!(" {}", theme.truncate(&entry.title, room)),
                theme.accent(),
            ));
            line.push_span(Span::styled(count, theme.dim()));
            line
        } else {
            Line::from(title(id))
        }
    };
    let children = index.children(&item.id);
    if !children.is_empty() {
        for id in children {
            push("Children", Some(Target::Item(*id)), related_row(id, false));
        }
    }
    let links = links::extract(&item.body);
    for url in links.urls {
        push(
            "Links",
            Some(Target::Url(url.clone())),
            Line::styled(
                theme.truncate(&url, width.saturating_sub(2).into()),
                theme.accent(),
            ),
        );
    }
    for id in &links.items {
        push("Links", Some(Target::Item(*id)), related_row(id, false));
    }
    for id in index.backlinks(&item.id) {
        push("Links", Some(Target::Backlink(*id)), related_row(id, true));
    }
    // `theme.row` puts the two-cell mark before every line, so a row has two cells less.
    let side_width = usize::from(side);
    let row_width = side_width.saturating_sub(2);
    if item.resources.is_empty() {
        let mut first = Some(Target::EmptyResources);
        for line in crate::theme::wrap(
            &Line::styled(
                "No resources. a adds a link, g a repository, f attaches a file.",
                theme.dim(),
            ),
            u16::try_from(row_width).unwrap_or(u16::MAX),
        ) {
            push("Resources", first.take(), line);
        }
    }
    for resource in &item.resources {
        let archive = match resource.archive {
            None => "not archived",
            Some(h) if detail.local_blobs.contains(&h) => "archived locally",
            Some(_) => "archive unavailable locally",
        };
        if let Some(repository) = resource.repository() {
            let (head, address, clone) =
                repository_rows(state, detail, resource, &repository, side_width);
            push(
                "Resources",
                Some(Target::Resource(resource.id.clone())),
                head,
            );
            push("Resources", None, address);
            if let Some(clone) = clone {
                push("Resources", None, clone);
            }
            if let Some(first) = resource.note.as_deref().and_then(|n| n.lines().next()) {
                push(
                    "Resources",
                    None,
                    theme.detail(theme.truncate(first, side_width.saturating_sub(6))),
                );
            }
            continue;
        }
        let line = if let Some(blob) = resource.file {
            file_row(state, detail, resource, blob, row_width)
        } else {
            let label = resource.title.as_deref().unwrap_or(&resource.url);
            Line::from(theme.truncate(&format!("[{archive}] {label}"), row_width))
        };
        push(
            "Resources",
            Some(Target::Resource(resource.id.clone())),
            line,
        );
        if let Some(first) = resource.note.as_deref().and_then(|n| n.lines().next()) {
            push(
                "Resources",
                None,
                theme.detail(theme.truncate(first, side_width.saturating_sub(2))),
            );
        }
        if let Some(hash) = resource.archive {
            push(
                "Resources",
                Some(Target::Copy(resource.id.clone(), hash)),
                theme.detail("archived copy"),
            );
        }
    }
    if wide {
        details(state, detail, &path, side, &mut rows);
        // The right column reads Details, Resources, Children, Links (§9 "Item").
        let order = |section: &str| match section {
            "header" => 0,
            "Stages" => 1,
            "Body" => 2,
            "Details" => 3,
            "Resources" => 4,
            "Children" => 5,
            _ => 6,
        };
        rows.sort_by_key(|row| order(row.section));
    }
    rows
}

/// A stored text as one printable, bounded line: control characters, line separators and format
/// characters (bidirectional controls, zero-width characters, tags) are dropped.
pub(crate) fn printable(text: &str) -> String {
    const MAX: usize = 300;
    let invisible = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{ad}'
                    | '\u{61c}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{2064}'
                    | '\u{2066}'..='\u{206f}'
                    | '\u{feff}'
                    | '\u{e0000}'..='\u{e007f}'
            )
    };
    let mut out: String = text
        .chars()
        .filter(|c| !invisible(*c))
        .take(MAX + 1)
        .collect();
    if out.chars().count() > MAX {
        out = out.chars().take(MAX).collect();
        out.push('…');
    }
    out.trim().to_owned()
}

/// The text of the address prompt of an edit: the stored address with `#BRANCH`, cleaned.
fn shown_address(repository: &noted_core::repository::Repository<'_>) -> String {
    let mut text = printable(repository.address);
    if let Some(git_ref) = repository.git_ref.map(printable).filter(|r| !r.is_empty()) {
        text.push('#');
        text.push_str(&git_ref);
    }
    text
}

/// What a repository is called: its title, else the host of its address, else the cleaned address.
fn repository_name(
    resource: &noted_core::Resource,
    repository: &noted_core::repository::Repository<'_>,
) -> String {
    let named = resource.title.as_deref().map(printable);
    named
        .filter(|t| !t.is_empty())
        .or_else(|| repository.host().map(printable).filter(|h| !h.is_empty()))
        .or_else(|| Some(printable(repository.address)).filter(|a| !a.is_empty()))
        .unwrap_or_else(|| "repository".to_owned())
}

/// The lines of a repository: the row, the address with `#BRANCH` (or what is wrong with it) and,
/// for an address that passes its check, the pin and whether this device has a clone, which
/// the snapshot's `clone_dirs` answers (no process runs). `width` is the panel's width.
fn repository_rows(
    state: &State,
    detail: &ItemDetail,
    resource: &noted_core::Resource,
    repository: &noted_core::repository::Repository<'_>,
    width: usize,
) -> (Line<'static>, Line<'static>, Option<Line<'static>>) {
    let theme = &state.shared.theme;
    let room = width.saturating_sub(2 + 6);
    let head = Line::from(vec![
        Span::styled("repo  ", theme.dim()),
        Span::raw(theme.truncate(&repository_name(resource, repository), room)),
    ]);
    // `theme.detail` puts four cells before the text, five in ASCII.
    let room = width.saturating_sub(2 + if theme.ascii { 5 } else { 4 });
    if repository.kind().is_err() {
        let text = format!(
            "this address fails its check: {}",
            shown_address(repository)
        );
        return (head, theme.detail(theme.truncate(&text, room)), None);
    }
    let address = theme.detail(theme.truncate(&shown_address(repository), room));
    let clone = clone_dir_name(&detail.item.id, &resource.id)
        .is_some_and(|name| state.shared.clone_dirs.contains(&name));
    let checked = state.item.checked.as_ref().filter(|c| {
        c.item == detail.item.id
            && c.rid == resource.id
            && c.address == repository.address
            && c.git_ref.as_deref() == repository.git_ref
            && c.pin.as_deref() == repository.pin
    });
    if let Some(checked) = checked {
        use unicode_width::UnicodeWidthStr;
        // The mark stays whole; the sentence gives way.
        const MARK: &str = " (checked just now)";
        let sentence = printable(&checked.state.to_string());
        let text = match room.checked_sub(MARK.width()).filter(|left| *left >= 12) {
            Some(left) => format!("{}{MARK}", theme.truncate(&sentence, left)),
            None => theme.truncate(&format!("{sentence}{MARK}"), room),
        };
        return (head, address, Some(theme.detail(text)));
    }
    let mut text = String::new();
    if let Some(pin) = repository.pin {
        text.push_str(&format!(
            "pin {}",
            printable(pin).chars().take(7).collect::<String>()
        ));
        text.push_str(theme.separator());
    }
    text.push_str(if clone {
        "clone on this device"
    } else {
        "no clone on this device"
    });
    if !clone {
        text.push_str(theme.separator());
        text.push_str("c clones it");
    }
    (
        head,
        address,
        Some(theme.detail(theme.truncate(&text, room))),
    )
}

/// The row of a file resource: `file  TITLE  PDF 1.2 MB`, the type and size when the
/// description is there and "not here yet" when the bytes are not. `width` is what is left
/// after the mark. The title is cut first, with a mark; the type and size stay while the
/// title keeps four cells, and below that the whole row is cut.
fn file_row(
    state: &State,
    detail: &ItemDetail,
    resource: &noted_core::Resource,
    blob: Hash,
    width: usize,
) -> Line<'static> {
    use unicode_width::UnicodeWidthStr;
    let theme = &state.shared.theme;
    let held = detail.files.iter().find(|f| f.blob == blob);
    let title = resource
        .title
        .as_deref()
        .or(held.and_then(|f| f.file_name.as_deref()))
        .unwrap_or("file");
    let facts = held
        .and_then(|f| f.description.as_ref())
        .map(|(media, size)| format!("{} {}", type_label(media), size_label(*size)));
    let (head, tail) = if held.is_some_and(|f| f.here) {
        (
            "file  ".to_owned(),
            facts.map(|f| format!("  {f}")).unwrap_or_default(),
        )
    } else {
        let kind = facts.map_or("file".to_owned(), |f| format!("file {f}"));
        (String::new(), format!(" ({kind}, not here yet)"))
    };
    let room = width.saturating_sub(head.width() + tail.width());
    if room < 4 {
        return Line::from(theme.truncate(&format!("{head}{title}{tail}"), width));
    }
    Line::from(vec![
        Span::styled(head, theme.dim()),
        Span::raw(theme.truncate(title, room)),
        Span::styled(tail, theme.dim()),
    ])
}

/// The rows of the Details panel: one fact each, `State` to `Changed`. The panel takes no key,
/// so its rows only hold the cursor.
fn details(state: &State, detail: &ItemDetail, path: &str, side: u16, rows: &mut Vec<Row>) {
    const KEY: usize = 9;
    let item = &detail.item;
    let index = &state.shared.index;
    let theme = &state.shared.theme;
    let room = u16::try_from(usize::from(side).saturating_sub(KEY + 1))
        .unwrap_or(1)
        .max(1);
    let mut fact = |key: &str, value: Line<'static>| {
        let mut wrapped = crate::theme::wrap(&value, room).into_iter();
        let mut first = true;
        for rest in wrapped.by_ref() {
            let head = if first {
                Span::styled(format!("{key:<KEY$}"), theme.dim())
            } else {
                Span::raw(" ".repeat(KEY))
            };
            first = false;
            let mut line = Line::from(head);
            line.spans.extend(rest.spans);
            rows.push(Row {
                section: "Details",
                target: Some(Target::Details),
                line,
                part: Part::Text,
            });
        }
    };
    let entry = index.get(&item.id);
    if let Some(status) = entry.and_then(noted_core::work_state) {
        let mut line = Line::from(theme.todo(status));
        line.push_span(format!(" {}", work_label(status)));
        fact("State", line);
    }
    if !item.tags.is_empty() {
        let mut labels = Line::default();
        for tag in &item.tags {
            if !labels.spans.is_empty() {
                labels.push_span(" ");
            }
            labels.push_span(Span::styled(
                format!("#{tag}"),
                theme.label(state.shared.config.labels.get(tag)),
            ));
        }
        fact("Labels", labels);
    }
    if let Some(due) = item.todo.as_ref().and_then(|t| t.due) {
        fact("Due", Line::from(due.to_string()));
    }
    if let Some(workflow) = item.todo.as_ref().and_then(|t| t.workflow.as_ref()) {
        fact("Workflow", Line::from(workflow.clone()));
    }
    if !path.is_empty() {
        fact("Parent", Line::from(path.to_owned()));
    }
    let progress = match entry {
        Some(e) if e.todo.is_some() => e.progress,
        _ => index.rollup(&item.id),
    };
    if !progress.is_empty() {
        let mut line = Line::from(progress::bar(progress, progress::CELLS, theme));
        line.push_span(format!(" {}", progress::label(progress)));
        fact("Progress", line);
    }
    let changed = state
        .shared
        .zone
        .to_datetime(item.updated)
        .strftime("%Y-%m-%d %H:%M")
        .to_string();
    fact("Changed", Line::from(changed));
}

/// Draws the item, keeping the cursor visible on short terminals.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    let item = &state.item;
    let Some(detail) = &item.detail else {
        state.shared.theme.empty(
            frame,
            area,
            item.error.as_deref().unwrap_or(if item.loading {
                "loading item"
            } else {
                "No item selected - Enter in Tree opens one"
            }),
        );
        return;
    };
    let rows = rows(
        state,
        detail,
        widths(state, area),
        &mut state.shared.budget(),
    );
    let cursor = selected_row(item, &rows);
    let header = rows.partition_point(|r| r.section == "header");
    let heading_height = u16::try_from(header)
        .unwrap_or(u16::MAX)
        .min(area.height.saturating_sub(5).max(1).min(area.height));
    let mut remaining = area;
    frame.render_widget(
        Paragraph::new(
            rows[..header]
                .iter()
                .take(heading_height.into())
                .map(|r| r.line.clone())
                .collect::<Vec<_>>(),
        ),
        Rect {
            height: heading_height,
            ..area
        },
    );
    remaining.y += heading_height;
    remaining.height -= heading_height;
    let current = rows.get(cursor).map(|r| r.section);
    let groups: Vec<_> = rows[header..]
        .chunk_by(|a, b| a.section == b.section)
        .collect();
    let ctx = Column {
        state,
        detail,
        rows: &rows,
        cursor,
    };
    if is_wide(state) {
        let (left, right) = columns(state, remaining);
        let (left_groups, right_groups): (Vec<_>, Vec<_>) = groups
            .into_iter()
            .partition(|group| LEFT.contains(&group[0].section));
        ctx.draw(frame, left, left_groups, current);
        ctx.draw(frame, right, right_groups, current);
    } else {
        let sections = groups
            .into_iter()
            .filter(|group| {
                frame.area().width >= crate::widgets::panel::NARROW
                    || Some(group[0].section) == current
            })
            .collect();
        ctx.draw(frame, remaining, sections, current);
    }
}

struct Column<'a> {
    state: &'a State,
    detail: &'a ItemDetail,
    rows: &'a [Row],
    cursor: usize,
}

impl Column<'_> {
    /// Stacks the panels of one column, each as high as its content, and drops the first ones
    /// when the focused panel would not fit.
    fn draw(
        &self,
        frame: &mut Frame,
        mut remaining: Rect,
        mut sections: Vec<&[Row]>,
        current: Option<&str>,
    ) {
        let Self {
            state,
            detail,
            rows,
            cursor,
        } = *self;
        let theme = &state.shared.theme;
        let height = |group: &[Row]| group.len() + 2;
        if let Some(focus) = sections
            .iter()
            .position(|group| Some(group[0].section) == current)
        {
            let mut wanted = sections[..=focus].iter().map(|g| height(g)).sum::<usize>();
            let mut first = 0;
            while first < focus && wanted > usize::from(remaining.height) {
                wanted -= height(sections[first]);
                first += 1;
            }
            sections.drain(..first);
        }
        for group in sections {
            if remaining.height < 2 {
                break;
            }
            let name = group[0].section;
            let focused = Some(name) == current;
            let count = match name {
                "Stages" => detail
                    .item
                    .todo
                    .as_ref()
                    .map(|t| progress::label(t.progress())),
                "Body" | "Details" => None,
                _ => Some(
                    group
                        .iter()
                        .filter(|r| {
                            r.target.is_some()
                                && !matches!(
                                    r.target,
                                    Some(Target::Copy(..) | Target::EmptyResources)
                                )
                        })
                        .count()
                        .to_string(),
                ),
            };
            let pane = Rect {
                height: remaining
                    .height
                    .min(u16::try_from(height(group)).unwrap_or(u16::MAX)),
                ..remaining
            };
            let inner =
                Panel::new(name, count, focused && state.prompt.is_none()).draw(theme, frame, pane);
            let selected = rows
                .get(cursor)
                .and_then(|r| group.iter().position(|other| std::ptr::eq(other, r)));
            // With the graph focused the selected node is marked in the graph and the list row
            // is not; the view scrolls to the line of the node.
            let graph_node = if name == "Stages" && state.item.graph_focus {
                group
                    .iter()
                    .position(|r| r.part == Part::Graph)
                    .zip(graph_node_row(state))
                    .map(|(first, row)| first + row)
            } else {
                None
            };
            let marked = if graph_node.is_some() { None } else { selected };
            let height = usize::from(inner.height);
            let mut skip = graph_node
                .or(selected)
                .map_or(0, |i| (i + 1).saturating_sub(height));
            let mut compact = None;
            if let Some(i) = selected
                && let Some(Target::Relation(id)) = group[i].target
            {
                let continuation = group[i + 1..]
                    .iter()
                    .take_while(|r| r.target.is_none())
                    .count();
                skip = (i + 1 + continuation).saturating_sub(height).min(i);
                // On an unusually long title the tail cannot fit beside the selection.
                // Lead with the state and count rather than losing them below the viewport.
                if continuation >= height
                    && let Some(entry) = state.shared.index.get(&id)
                {
                    let links =
                        noted_core::graph::tracker_links(&state.shared.index, &detail.item.id);
                    let role = if links.parent.is_some_and(|parent| parent.id == id) {
                        "Parent"
                    } else {
                        "Child"
                    };
                    let summary = crate::widgets::graph::relation_progress(entry);
                    let line = Line::from(format!("{role}: {summary} {}", entry.title));
                    compact = Some(crate::theme::wrap(&line, inner.width.saturating_sub(2)));
                }
            }
            let lines = group
                .iter()
                .enumerate()
                .skip(skip)
                .take(inner.height.into())
                .map(|(i, r)| {
                    let line = compact
                        .as_ref()
                        .and_then(|lines| lines.get(i - skip))
                        .unwrap_or(&r.line);
                    theme.row(marked == Some(i), line.clone())
                })
                .collect::<Vec<_>>();
            frame.render_widget(Paragraph::new(lines), inner);
            remaining.y += pane.height;
            remaining.height -= pane.height;
        }
    }
}

/// Whether this view binds the action.
pub fn offers(state: &State, action: Action) -> bool {
    let Some(detail) = &state.item.detail else {
        return false;
    };
    let target = state.item.target();
    match action {
        Action::Edit => !matches!(
            target,
            Some(Target::Relation(_) | Target::Overflow | Target::EmptyResources)
        ),
        Action::AddStage => detail.item.todo.is_some() || state.item.on_resources(),
        Action::CancelReopen => match state.item.repository() {
            Some(resource) => resource.repository().is_some_and(|r| r.kind().is_ok()),
            None => detail.item.todo.is_some(),
        },
        // On a repository row `u` asks about git; on any other row it is the sync of every view.
        Action::UpdateRepository => true,
        Action::AttachFile => state.item.on_resources(),
        Action::AddRepository if state.item.on_resources() && !state.item.graph_focus => true,
        Action::AddRepository => offers(state, Action::First),
        Action::CopyPath => state.item.clone_path(&state.shared).is_some(),
        Action::OpenFile => state
            .item
            .described_file()
            .is_some_and(|(_, media, _)| crate::worker::viewer_extension(media).is_some()),
        Action::SetStatus if state.item.file().is_some() => state.item.described_file().is_some(),
        Action::SetStatus if state.item.repository().is_some() => state
            .item
            .repository()
            .and_then(|resource| resource.repository())
            .is_some_and(|r| r.kind().is_ok()),
        Action::Rename | Action::Delete if state.item.on_resources() => {
            state.item.resource().is_some()
        }
        Action::EditNeeds | Action::Rename | Action::Delete | Action::SetStatus => {
            matches!(target, Some(Target::Stage(_)))
        }
        Action::Tick => state
            .item
            .stage_status()
            .is_some_and(|s| s != StageStatus::Done),
        Action::ReorderUp | Action::ReorderDown => {
            let (Some(Target::Stage(id)), Some(todo)) = (target, &detail.item.todo) else {
                return false;
            };
            todo.stages
                .iter()
                .position(|s| &s.id == id)
                .is_some_and(|i| {
                    if action == Action::ReorderUp {
                        i > 0
                    } else {
                        i + 1 < todo.stages.len()
                    }
                })
        }
        Action::Archive => state
            .item
            .resource()
            .is_some_and(|r| r.kind() == ResourceKind::Link),
        Action::Open | Action::OpenLink => match target {
            Some(Target::Resource(_) | Target::Copy(..)) => {
                match state.item.resource().map(|r| (r.kind(), r.file)) {
                    Some((ResourceKind::Repository, _)) => false,
                    Some((_, Some(_))) => state.item.described_file().is_some(),
                    other => other.is_some(),
                }
            }
            Some(Target::Url(_)) => true,
            Some(Target::Relation(id) | Target::Item(id) | Target::Backlink(id)) => {
                state.shared.index.get(id).is_some()
            }
            Some(Target::Overflow) => action == Action::Open,
            _ => false,
        },
        Action::Down
        | Action::Up
        | Action::First
        | Action::Last
        | Action::Collapse
        | Action::Expand
            if state.item.graph_focus =>
        {
            graph_walk(state, action).is_some()
        }
        Action::Collapse | Action::Expand => false,
        Action::NextTab if state.item.graph_focus => true,
        Action::NextTab if graph_layout(state).is_some() => true,
        Action::PrevTab if state.item.graph_focus => true,
        Action::Down
        | Action::Up
        | Action::First
        | Action::Last
        | Action::NextTab
        | Action::PrevTab => state.item.next_row(action).is_some(),
        Action::CopyLink => match state.item.repository() {
            Some(resource) => resource
                .repository()
                .and_then(|r| r.clone_command(&detail.item.id, &resource.id))
                .is_some(),
            None => true,
        },
        Action::EditTags
        | Action::ExternalEdit
        | Action::AddChild
        | Action::AddTodo
        | Action::AddChildTodo => true,
        _ => false,
    }
}
