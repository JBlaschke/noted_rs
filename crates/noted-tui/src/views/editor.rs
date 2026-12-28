//! Edit one text of the loaded revision: an item body, a stage or resource note, or a stage
//! description. Only the store worker writes the item, the template or a draft.

use crate::editor::{Command, Editor, Mode, Outcome, highlight::HighlightCache};
use crate::widgets::panel::Panel;
use noted_core::limits::HIGHLIGHT_MAX_LINE_BYTES;
use noted_core::{
    DocPath, Expect, Hash, Item, ItemId, Workflow,
    ops::{ItemPatch, StageKey, StagesEdit, WorkflowEdit},
};
use ratatui::{Frame, layout::Rect, text::Line};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fmt,
};

use crate::{
    Effect, Msg, State, ViewId,
    app::{ItemLoaded, Message, OpDone, OpRequest, TextTarget, WorkflowLoaded},
    theme::Theme,
    widgets::{
        markdown,
        prompt::{Answer, Prompt},
    },
};

const OWNER: ViewId = ViewId::Editor;
const LEAVE: &str = "leave-editor";
const STAGE_GONE: &str = "the stage is gone";
const RESOURCE_GONE: &str = "the resource is gone";
const TEMPLATE_GONE: &str = "the template is gone";
const TEMPLATE_CHANGED: &str = "the template changed";

/// What is edited: an item body or one of the other texts.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Body(ItemId),
    Text(TextTarget),
}

impl Target {
    fn label(&self) -> &'static str {
        match self {
            Target::Body(_) => "body",
            Target::Text(TextTarget::StageDescription { .. }) => "description",
            Target::Text(_) => "note",
        }
    }

    // What a stale save found changed.
    fn place(&self) -> &'static str {
        match self {
            Target::Text(TextTarget::StageDescription { .. }) => "the template",
            _ => "the item",
        }
    }

    fn read(&self) -> Effect {
        match self {
            Target::Body(id)
            | Target::Text(
                TextTarget::StageNote { id, .. } | TextTarget::ResourceNote { id, .. },
            ) => Effect::LoadItem(*id),
            Target::Text(TextTarget::StageDescription { slug, .. }) => {
                Effect::LoadWorkflow(slug.clone())
            }
        }
    }

    fn path(&self) -> Option<DocPath> {
        match self {
            Target::Body(id)
            | Target::Text(
                TextTarget::StageNote { id, .. } | TextTarget::ResourceNote { id, .. },
            ) => Some(DocPath::item(id)),
            Target::Text(TextTarget::StageDescription { slug, .. }) => DocPath::workflow(slug).ok(),
        }
    }

    // A row is a position in one revision: after a change it may name another stage.
    fn found_again(&self) -> bool {
        !matches!(
            self,
            Target::Text(TextTarget::StageDescription {
                stage: StageKey::Row(_),
                ..
            })
        )
    }
}

/// The value an op stores for the text: a note or description that is empty is removed.
fn payload(target: &Target, text: &str) -> Option<String> {
    match target {
        Target::Body(_) => Some(text.to_owned()),
        Target::Text(TextTarget::StageDescription { .. }) => {
            (!text.is_empty()).then(|| text.to_owned())
        }
        Target::Text(_) => {
            let text = text.trim_end_matches(['\r', '\n']);
            (!text.trim().is_empty()).then(|| text.to_owned())
        }
    }
}

fn same(target: &Target, a: &str, b: &str) -> bool {
    payload(target, a) == payload(target, b)
}

fn request(target: &Target, hash: Hash, text: &str) -> OpRequest {
    let expect = Expect::Hash(hash);
    let note = payload(target, text);
    match target {
        Target::Body(id) => OpRequest::Update {
            id: *id,
            patch: ItemPatch {
                body: Some(text.to_owned()),
                ..Default::default()
            },
            expect,
        },
        Target::Text(TextTarget::StageNote { id, stage }) => OpRequest::EditStages {
            id: *id,
            edit: StagesEdit::SetNote {
                stage: stage.clone(),
                note,
            },
            expect,
        },
        Target::Text(TextTarget::ResourceNote { id, resource }) => OpRequest::SetResourceNote {
            id: *id,
            resource: resource.clone(),
            note,
            expect,
        },
        Target::Text(TextTarget::StageDescription { slug, stage }) => OpRequest::EditWorkflow {
            slug: slug.clone(),
            edit: WorkflowEdit::Describe {
                stage: stage.clone(),
                description: note,
            },
            expect,
        },
    }
}

fn label_of(request: &OpRequest) -> &'static str {
    match request {
        OpRequest::EditWorkflow { .. } => "description",
        OpRequest::EditStages { .. } | OpRequest::SetResourceNote { .. } => "note",
        _ => "body",
    }
}

fn saving(label: &str) -> String {
    format!("saving {label}")
}

fn stage_of<'a>(
    workflow: &'a Workflow,
    key: &StageKey,
) -> Option<&'a noted_core::workflow::StageDef> {
    match key {
        StageKey::Id(id) => workflow
            .stages
            .iter()
            .find(|stage| stage.id.as_deref() == Some(id)),
        StageKey::Row(row) => workflow.stages.get(*row),
    }
}

/// A read of the store the editor asked for, to pair with its reply.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Read {
    Item(ItemId),
    Workflow(String),
}

struct Found {
    lead: Option<String>,
    title: String,
    text: String,
}

enum Missing {
    Gone(&'static str),
    Failed(String),
}

fn found_in_item(target: &Target, item: &Item) -> Result<Found, &'static str> {
    Ok(match target {
        Target::Body(_) => Found {
            lead: None,
            title: item.title.clone(),
            text: item.body.clone(),
        },
        Target::Text(TextTarget::StageNote { stage, .. }) => {
            let stage = item
                .todo
                .as_ref()
                .and_then(|todo| todo.stage(stage))
                .ok_or(STAGE_GONE)?;
            Found {
                lead: Some("Stage".into()),
                title: stage.name.clone(),
                text: stage.note.clone().unwrap_or_default(),
            }
        }
        Target::Text(TextTarget::ResourceNote { resource, .. }) => {
            let resource = item
                .resources
                .iter()
                .find(|r| r.id == *resource)
                .ok_or(RESOURCE_GONE)?;
            let title = resource
                .title
                .clone()
                .or_else(|| {
                    resource
                        .repository()
                        .and_then(|r| r.host().map(str::to_owned))
                })
                .unwrap_or_else(|| resource.url.clone());
            // A stored title is text from a file, never trusted: it goes to the terminal clean.
            let title = super::item::printable(&title);
            Found {
                lead: Some("Note".into()),
                // A repository with a bad address has neither a title nor a link address.
                title: if title.is_empty() {
                    "repository".to_owned()
                } else {
                    title
                },
                text: resource.note.clone().unwrap_or_default(),
            }
        }
        Target::Text(TextTarget::StageDescription { .. }) => return Err(TEMPLATE_CHANGED),
    })
}

fn found_in_workflow(target: &Target, workflow: &Workflow) -> Result<Found, &'static str> {
    let Target::Text(TextTarget::StageDescription { slug, stage }) = target else {
        return Err(TEMPLATE_CHANGED);
    };
    let stage = stage_of(workflow, stage).ok_or(STAGE_GONE)?;
    Ok(Found {
        lead: Some(slug.clone()),
        title: stage.name.clone(),
        text: stage.description.clone().unwrap_or_default(),
    })
}

#[derive(Debug, Clone)]
enum Save {
    Writing {
        request: Box<OpRequest>,
        text: String,
        leave: bool,
        retry: bool,
    },
    Checking {
        leave: bool,
        submitted: String,
    },
}

#[derive(Debug, Clone)]
struct SaveIntent {
    text: String,
    leave: bool,
}

#[derive(Debug, Clone)]
struct Preview {
    target: Target,
    revision: u64,
    seq: u64,
    width: u16,
    theme: Theme,
    lines: Vec<Line<'static>>,
}

struct Source {
    editor: Editor,
    cache: RefCell<HighlightCache>,
}

impl Source {
    fn new(editor: Editor) -> Self {
        Self {
            editor,
            cache: RefCell::new(HighlightCache::new(HIGHLIGHT_MAX_LINE_BYTES)),
        }
    }
}

// A cloned buffer can acquire a different edit history at the same revision number.
impl Clone for Source {
    fn clone(&self) -> Self {
        Self::new(self.editor.clone())
    }
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source")
            .field("editor", &self.editor)
            .finish_non_exhaustive()
    }
}

/// The editor, what it edits and the revision against which it will save.
#[derive(Clone, Debug, Default)]
pub struct EditorState {
    // The local worker is FIFO; its replies carry the item or slug but no requester.
    pub(crate) opening: u64,
    reads: VecDeque<(Read, Option<u64>)>,
    writes: VecDeque<u64>,
    // The opening whose `saving` notice was last shown, and the dismissal message to show.
    saving_shown: Option<u64>,
    abandoned: Option<String>,
    // The message that says the text was kept, while it is still the one shown.
    kept: Option<Message>,
    target: Option<Target>,
    hash: Option<Hash>,
    lead: Option<String>,
    title: String,
    original: String,
    input: Option<Source>,
    page_height: Cell<usize>,
    changed_elsewhere: bool,
    hide_wide_preview: bool,
    narrow_preview: bool,
    source_visible: Cell<bool>,
    rendered: RefCell<Option<Preview>>,
    pub(crate) preview_pending: bool,
    save: Option<Save>,
    following: VecDeque<SaveIntent>,
}

impl EditorState {
    fn dirty(&self) -> bool {
        self.input.as_ref().is_some_and(|input| {
            let buffer = input.editor.buffer();
            buffer.len() != self.original.len() || buffer.text() != self.original
        })
    }

    fn label(&self) -> &'static str {
        self.target.as_ref().map_or("body", Target::label)
    }

    pub(crate) fn command_line(&self) -> Option<&str> {
        self.input.as_ref()?.editor.command_line()
    }

    pub(crate) fn highlighting(&self) -> bool {
        self.source_visible.get()
            && self
                .input
                .as_ref()
                .is_some_and(|input| input.cache.borrow().behind())
    }

    fn shows_preview(&self, width: u16) -> bool {
        if width >= 100 {
            !self.hide_wide_preview
        } else {
            self.narrow_preview
        }
    }

    /// Record a read in worker order; `opening` is set when this editor asked for it.
    pub(crate) fn observe_read(&mut self, effect: &Effect, opening: Option<u64>) {
        let read = match effect {
            Effect::LoadItem(id) => Read::Item(*id),
            Effect::LoadWorkflow(slug) => Read::Workflow(slug.clone()),
            _ => return,
        };
        self.reads.push_back((read, opening));
    }

    fn requested_read(&mut self, read: &Read) -> bool {
        let Some(i) = self.reads.iter().position(|(r, _)| r == read) else {
            return false;
        };
        self.reads.remove(i) == Some((read.clone(), Some(self.opening)))
    }

    // What an explicit save of this opening can no longer do once the opening is dismissed.
    fn abandoned_save(&self) -> Option<String> {
        let label = self.label();
        match &self.save {
            Some(Save::Checking { .. }) => Some(format!(
                "{label} not saved; {} changed elsewhere and the editor was left",
                self.target.as_ref().map_or("the item", Target::place)
            )),
            Some(Save::Writing { text, .. }) => self
                .following
                .iter()
                .any(|next| next.text != *text)
                .then(|| {
                    format!(
                        "later {label} changes not saved; the editor was left before they were sent"
                    )
                }),
            None => None,
        }
    }

    fn reset(&mut self) {
        *self = Self {
            opening: self.opening.wrapping_add(1),
            reads: std::mem::take(&mut self.reads),
            writes: std::mem::take(&mut self.writes),
            saving_shown: self.saving_shown,
            abandoned: self.abandoned_save().or_else(|| self.abandoned.take()),
            hide_wide_preview: self.hide_wide_preview,
            ..Default::default()
        };
    }

    fn open(&mut self, target: Target, hash: Hash) -> Vec<Effect> {
        self.reset();
        let read = target.read();
        self.target = Some(target);
        self.hash = Some(hash);
        vec![read]
    }

    fn write(&mut self, hash: Hash, text: String, leave: bool, retry: bool) -> Vec<Effect> {
        let Some(target) = &self.target else {
            return vec![];
        };
        let request = Box::new(request(target, hash, &text));
        self.writes.push_back(self.opening);
        self.save = Some(Save::Writing {
            request: request.clone(),
            text,
            leave,
            retry,
        });
        vec![Effect::Op {
            owner: OWNER,
            request,
        }]
    }
}

// Say that the text stays in the editor. Leaving the editor takes the claim back.
fn keep(state: &mut State, why: &str) {
    state.editor.following.clear();
    let message = Message::error(format!("{why}; text kept here (ctrl-o writes a draft)"));
    state.editor.kept = Some(message.clone());
    state.shared.message = Some(message);
}

fn submit(state: &mut State, leave_after: bool) -> Vec<Effect> {
    let ed = &mut state.editor;
    let (Some(target), Some(hash)) = (ed.target.clone(), ed.hash) else {
        return vec![];
    };
    if ed.save.is_some() {
        if let Some(input) = &ed.input {
            let text = input.editor.buffer().text();
            if let Some(last) = ed.following.back_mut().filter(|last| last.text == text) {
                last.leave |= leave_after;
            } else {
                ed.following.push_back(SaveIntent {
                    text,
                    leave: leave_after,
                });
            }
        }
        return vec![];
    }
    let Some(text) = unsaved_text(ed) else {
        return if leave_after { leave(state) } else { vec![] };
    };
    if same(&target, &text, &ed.original) {
        // Only what the store drops anyway differs: nothing to write.
        ed.original = text;
        if leave_after {
            return leave(state);
        }
        state.shared.message = Some(Message::notice("nothing to save"));
        return vec![];
    }
    ed.write(hash, text, leave_after, false)
}

// Leave the editor. Whatever the footer said about this opening's save must stay true.
fn leave(state: &mut State) -> Vec<Effect> {
    let ed = &mut state.editor;
    if let Some(Save::Writing { request, .. }) = &ed.save {
        ed.saving_shown = Some(ed.opening);
        state.shared.message = Some(Message::notice(saving(label_of(request))));
    } else if ed.kept.is_some() && state.shared.message == ed.kept {
        state.shared.message = Some(Message::notice(format!(
            "{} not saved; the editor was left",
            ed.label()
        )));
    }
    ed.reset();
    vec![Effect::Msg(Box::new(Msg::Back))]
}

// An answer to this opening's read: the first text, or the text a stale save checks against.
fn arrived(state: &mut State, found: Result<(Found, Hash), Missing>) -> Vec<Effect> {
    let ed = &mut state.editor;
    let checking = match ed.save.take() {
        Some(Save::Checking { leave, submitted }) => Some((leave, submitted)),
        other => {
            ed.save = other;
            if ed.input.is_some() {
                return vec![];
            }
            None
        }
    };
    let Some(target) = ed.target.clone() else {
        return vec![];
    };
    let found = match found {
        Ok((_, hash)) if checking.is_none() && !target.found_again() && ed.hash != Some(hash) => {
            Err(Missing::Gone(TEMPLATE_CHANGED))
        }
        other => other,
    };
    match (checking, found) {
        (_, Err(Missing::Failed(error))) => {
            ed.following.clear();
            state.shared.message = Some(Message::error(error));
            if state.editor.input.is_none() {
                return leave(state);
            }
        }
        (None, Err(Missing::Gone(reason))) => {
            state.shared.message = Some(Message::error(reason));
            return leave(state);
        }
        (Some(_), Err(Missing::Gone(reason))) => {
            let reason = if reason == STAGE_GONE && !target.found_again() {
                TEMPLATE_CHANGED
            } else {
                reason
            };
            keep(state, reason);
        }
        (Some((leave, submitted)), Ok((found, hash))) => {
            if target.found_again() && same(&target, &found.text, &ed.original) {
                return ed.write(hash, submitted, leave, true);
            }
            let why = if target.found_again() {
                format!("{} changed elsewhere", target.label())
            } else {
                TEMPLATE_CHANGED.to_owned()
            };
            keep(state, &why);
        }
        (None, Ok((found, hash))) => {
            ed.changed_elsewhere = ed.hash != Some(hash);
            ed.hash = Some(hash);
            ed.lead = found.lead;
            ed.title = found.title;
            ed.original = found.text;
            ed.input = Some(Source::new(Editor::new(&ed.original, state.shared.vim)));
        }
    }
    vec![]
}

fn item_loaded(state: &mut State, reply: &ItemLoaded) -> Vec<Effect> {
    let Some(target) = state.editor.target.clone() else {
        return vec![];
    };
    let found = match &reply.result {
        Ok(detail) => found_in_item(&target, &detail.item)
            .map(|found| (found, detail.hash))
            .map_err(Missing::Gone),
        Err(error) => Err(Missing::Failed(error.clone())),
    };
    arrived(state, found)
}

fn workflow_loaded(state: &mut State, reply: &WorkflowLoaded) -> Vec<Effect> {
    let Some(target) = state.editor.target.clone() else {
        return vec![];
    };
    let found = match &reply.result {
        Ok(Some((workflow, hash))) => found_in_workflow(&target, workflow)
            .map(|found| (found, *hash))
            .map_err(Missing::Gone),
        Ok(None) => Err(Missing::Gone(TEMPLATE_GONE)),
        Err(error) => Err(Missing::Failed(error.clone())),
    };
    arrived(state, found)
}

/// Whether the reply answers a write of this editor, whatever it edited.
pub(crate) fn is_body_write(reply: &OpDone) -> bool {
    reply.owner == OWNER
        && match &reply.request {
            OpRequest::Update { patch, .. } => patch.body.is_some(),
            OpRequest::EditStages {
                edit: StagesEdit::SetNote { .. },
                ..
            }
            | OpRequest::SetResourceNote { .. }
            | OpRequest::EditWorkflow {
                edit: WorkflowEdit::Describe { .. },
                ..
            } => true,
            _ => false,
        }
}

fn saved(state: &mut State, reply: &OpDone) -> Vec<Effect> {
    let ed = &mut state.editor;
    let Some(Save::Writing {
        request,
        text,
        leave: leave_after,
        retry,
    }) = ed.save.clone()
    else {
        return vec![];
    };
    let Some(target) = ed.target.clone() else {
        return vec![];
    };
    if *request != reply.request {
        ed.save = None;
        keep(state, "save not confirmed");
        return vec![];
    }
    ed.save = None;
    match &reply.result {
        Ok(ok) => {
            let path = target.path();
            let hash = match ok.changes.as_slice() {
                [change] if Some(&change.path) == path.as_ref() => change.hash,
                _ => None,
            };
            let Some(hash) = hash else {
                keep(state, "save not confirmed");
                return vec![];
            };
            ed.hash = Some(hash);
            ed.original.clone_from(&text);
            ed.changed_elsewhere = false;
            state.shared.message = Some(Message::info(format!("{} saved", target.label())));
            let mut leave_after = leave_after;
            while let Some(next) = ed.following.pop_front() {
                if !same(&target, &next.text, &text) {
                    return ed.write(hash, next.text, next.leave, false);
                }
                leave_after |= next.leave;
            }
            if leave_after && !ed.dirty() {
                return leave(state);
            }
        }
        Err(err) if err.stale && !retry => {
            ed.changed_elsewhere = true;
            ed.save = Some(Save::Checking {
                leave: leave_after,
                submitted: text,
            });
            return vec![target.read()];
        }
        Err(err) => {
            ed.following.clear();
            state.shared.message = Some(Message::error(&err.message));
        }
    }
    vec![]
}

fn outcome(state: &mut State, outcome: Outcome) -> Vec<Effect> {
    let ed = &mut state.editor;
    match outcome {
        Outcome::None => (),
        Outcome::Changed => ed.preview_pending = ed.shows_preview(state.shared.size.0),
        Outcome::Message(message) => state.shared.message = Some(Message::notice(message)),
        Outcome::Command(Command::Save) => return submit(state, false),
        Outcome::Command(Command::SaveQuit) => return submit(state, true),
        Outcome::Command(Command::Draft) => {
            return ed
                .input
                .as_ref()
                .map(|input| Effect::WriteDraft(input.editor.buffer().text()))
                .into_iter()
                .collect();
        }
        Outcome::Command(Command::Preview) => {
            if state.shared.size.0 >= 100 {
                ed.hide_wide_preview = !ed.hide_wide_preview;
            } else {
                ed.narrow_preview = !ed.narrow_preview;
            }
            ed.preview_pending = false;
        }
        Outcome::Command(Command::Leave | Command::Quit) if ed.save.is_some() => {
            ed.saving_shown = Some(ed.opening);
            state.shared.message = Some(Message::notice(saving(ed.label())));
        }
        Outcome::Command(Command::Quit) if ed.dirty() => {
            state.shared.message =
                Some(Message::notice("unsaved changes · :w saves · :q! discards"));
        }
        Outcome::Command(Command::Leave) if ed.dirty() => {
            state.prompt = Some(Prompt::choice(
                OWNER,
                LEAVE,
                &format!("Unsaved {}", ed.label()),
                vec!["Save".into(), "Discard".into(), "Keep editing".into()],
                2,
            ));
        }
        Outcome::Command(Command::Quit | Command::Leave | Command::ForceQuit) => {
            return leave(state);
        }
    }
    vec![]
}

// The opening that wrote is gone: report a refusal, and settle only its own `saving` notice.
fn dismissed_reply(state: &mut State, opening: Option<u64>, reply: &OpDone) {
    let label = label_of(&reply.request);
    let message = &mut state.shared.message;
    match &reply.result {
        Err(err) => {
            *message = Some(Message::error(format!(
                "earlier {label} save failed: {}",
                err.message
            )));
        }
        Ok(_) => {
            if opening.is_some()
                && state.editor.saving_shown == opening
                && message.as_ref() == Some(&Message::notice(saving(label)))
            {
                *message = Some(Message::info(format!("{label} saved")));
            }
        }
    }
}

/// Handle editor input and store replies.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    let effects = route(state, msg);
    if let Some(text) = state.editor.abandoned.take() {
        state.shared.message = Some(Message::error(text));
    }
    effects
}

fn route(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    let ed = &mut state.editor;
    Some(match msg {
        Msg::OpenEditor(id, hash) => ed.open(Target::Body(*id), *hash),
        Msg::OpenText { target, hash } => ed.open(Target::Text((**target).clone()), *hash),
        Msg::ItemLoaded(reply) => {
            if ed.requested_read(&Read::Item(reply.id)) && state.view == OWNER {
                item_loaded(state, reply)
            } else {
                vec![]
            }
        }
        Msg::WorkflowLoaded(reply) => {
            if ed.requested_read(&Read::Workflow(reply.slug.clone())) && state.view == OWNER {
                workflow_loaded(state, reply)
            } else {
                vec![]
            }
        }
        Msg::OpDone(reply) if is_body_write(reply) => {
            let opening = ed.writes.pop_front();
            if opening == Some(ed.opening) && state.view == OWNER {
                saved(state, reply)
            } else {
                dismissed_reply(state, opening, reply);
                vec![]
            }
        }
        _ if state.view != OWNER => return None,
        Msg::Key(k) => {
            let Some(input) = &mut ed.input else {
                return Some(if k.code == crossterm::event::KeyCode::Esc {
                    leave(state)
                } else {
                    vec![]
                });
            };
            let result = input.editor.key(*k, ed.page_height.get());
            outcome(state, result)
        }
        Msg::Paste(text) => {
            let result = ed
                .input
                .as_mut()
                .map_or(Outcome::None, |input| input.editor.paste(text));
            outcome(state, result)
        }
        Msg::Resize { width, .. } => {
            if *width >= 100 {
                ed.narrow_preview = false;
            }
            vec![]
        }
        Msg::Reloaded(snapshot) => {
            if let (Some(target), Some(hash)) = (&ed.target, ed.hash) {
                ed.changed_elsewhere = match target {
                    Target::Text(TextTarget::StageDescription { slug, stage }) => !snapshot
                        .workflows
                        .iter()
                        .find(|(s, _)| s == slug)
                        .and_then(|(_, workflow)| stage_of(workflow, stage))
                        .is_some_and(|def| {
                            same(
                                target,
                                def.description.as_deref().unwrap_or(""),
                                &ed.original,
                            )
                        }),
                    Target::Body(id)
                    | Target::Text(
                        TextTarget::StageNote { id, .. } | TextTarget::ResourceNote { id, .. },
                    ) => snapshot.index.get(id).map(|e| e.hash) != Some(hash),
                };
            }
            vec![]
        }
        Msg::RefreshEditorPreview => {
            ed.preview_pending = false;
            vec![]
        }
        Msg::PromptDone {
            tag: LEAVE, answer, ..
        } => match answer {
            Answer::Choice(0) => submit(state, true),
            Answer::Choice(1) => leave(state),
            _ => vec![],
        },
        _ => return None,
    })
}

/// Render the editor composer in the body of the frame.
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    let ed = &state.editor;
    let theme = state.shared.theme;
    let Some(input) = &ed.input else {
        Panel::new(&format!("Loading {}", ed.label()), None, true).draw(&theme, frame, area);
        return;
    };
    let show_preview = ed.shows_preview(frame.area().width);
    let split = show_preview && frame.area().width >= 100;
    let width = if split { area.width / 2 } else { area.width };
    let pane = Rect { width, ..area };
    let mark = if !ed.dirty() {
        ""
    } else if theme.ascii {
        " *"
    } else {
        " ●"
    };
    let changed = if ed.changed_elsewhere {
        " changed elsewhere"
    } else {
        ""
    };
    let name = match &ed.lead {
        Some(lead) => format!("{lead}{}{}", theme.separator(), ed.title),
        None => ed.title.clone(),
    };
    let room = usize::from(width).saturating_sub(4 + Line::from(mark).width() + changed.len());
    let title = format!("{}{}{}", theme.truncate(&name, room), mark, changed);
    let cursor = input.editor.cursor();
    let buffer = input.editor.buffer();
    let column = buffer.line(cursor.line)[..cursor.col].chars().count() + 1;
    let status = input.editor.status();
    let position = format!("{status} {}:{column}", cursor.line + 1);
    let focused = state.prompt.is_none();
    let show_source = !show_preview || split;
    ed.source_visible
        .set(show_source && !Panel::inner(pane).is_empty());
    if show_source {
        let mut panel = Panel::new(&title, None, focused);
        panel.bottom = Some(Line::styled(position.trim_start(), theme.dim()).right_aligned());
        let inner = panel.draw(&theme, frame, pane);
        if !inner.is_empty() {
            ed.page_height.set(usize::from(inner.height));
        }
        let cursor = crate::widgets::editor::draw(
            &input.editor,
            &input.cache,
            &theme,
            &mut state.shared.step_budget(),
            frame,
            inner,
        );
        if focused && let Some(cell) = cursor {
            frame.set_cursor_position(cell);
        }
    }
    if show_preview {
        let preview = if split {
            Rect::new(pane.right(), area.y, area.width - width, area.height)
        } else {
            area
        };
        let rows = Panel::new("Preview", None, !split && state.prompt.is_none())
            .draw(&theme, frame, preview);
        if !rows.is_empty()
            && !ed.preview_pending
            && let Some(target) = &ed.target
        {
            let mut cache = ed.rendered.borrow_mut();
            let revision = buffer.revision();
            let seq = state.shared.seq;
            if cache.as_ref().is_some_and(|p| {
                p.target != *target
                    || p.revision != revision
                    || p.seq != seq
                    || p.width != rows.width
                    || p.theme != theme
            }) {
                *cache = None;
            }
            let preview = cache.get_or_insert_with(|| Preview {
                target: target.clone(),
                revision,
                seq,
                width: rows.width,
                theme,
                lines: markdown::render(
                    &buffer.text(),
                    &state.shared.index,
                    &theme,
                    rows.width,
                    &mut state.shared.budget(),
                ),
            });
            let height = usize::from(rows.height);
            let last = preview.lines.len().saturating_sub(height);
            let top = cursor.line.saturating_sub(height - 1).min(last);
            for (y, line) in (rows.y..rows.bottom()).zip(&preview.lines[top..]) {
                frame.render_widget(
                    line,
                    Rect {
                        y,
                        height: 1,
                        ..rows
                    },
                );
            }
        }
    }
}

/// Editor-specific hint entries, in priority order.
pub fn hints(state: &State) -> Vec<(&'static str, &'static str)> {
    if state.shared.vim
        && let Some(source) = &state.editor.input
    {
        return match source.editor.mode() {
            Mode::Normal => vec![
                (":w", "save"),
                (":q", "leave"),
                ("i", "insert"),
                ("F2", "preview"),
                ("ctrl-o", "draft"),
                ("u", "undo"),
            ],
            Mode::Insert => vec![
                ("ctrl-s", "save"),
                ("F2", "preview"),
                ("ctrl-o", "draft"),
                ("esc", "normal"),
            ],
            Mode::Visual | Mode::VisualLine => vec![
                ("d", "delete"),
                ("c", "change"),
                ("y", "yank"),
                ("esc", "normal"),
            ],
        };
    }
    vec![
        ("ctrl-s", "save"),
        ("F2", "preview"),
        ("ctrl-o", "draft"),
        ("ctrl-u/r", "undo/redo"),
        ("esc", "back"),
    ]
}

/// The exact unsaved body, if interrupting would otherwise lose work.
pub fn unsaved_text(state: &EditorState) -> Option<String> {
    let input = state.input.as_ref()?;
    // Even an undo to the original can be newer than a write still in flight.
    (state.dirty() || state.save.is_some()).then(|| input.editor.buffer().text())
}

/// Whether this view binds the action.
pub fn offers(_state: &State, _action: crate::keymap::Action) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyCode;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn preview_work_waits_for_draw_and_reuses_a_matching_key() {
        let mut s = State::default();
        crate::update(
            &mut s,
            Msg::Resize {
                width: 100,
                height: 10,
            },
        );
        crate::update(
            &mut s,
            Msg::OpenEditor(ItemId::generate(), Hash::of(b"sample")),
        );
        s.editor.input = Some(Source::new(Editor::new("word", false)));
        let draw_at = |s: &State, width| {
            let mut term = Terminal::new(TestBackend::new(width, 10)).unwrap();
            term.draw(|f| draw(s, f, f.area())).unwrap();
        };
        draw_at(&s, 100);
        let revision = s.editor.rendered.borrow().as_ref().unwrap().revision;
        // A cache hit keeps these exact rows, independent of cursor or available height.
        s.editor
            .rendered
            .borrow_mut()
            .as_mut()
            .unwrap()
            .lines
            .clear();
        handle(&mut s, &Msg::Key(KeyCode::Right.into()));
        draw_at(&s, 100);
        assert!(
            s.editor
                .rendered
                .borrow()
                .as_ref()
                .unwrap()
                .lines
                .is_empty()
        );
        draw_at(&s, 120);
        assert!(
            !s.editor
                .rendered
                .borrow()
                .as_ref()
                .unwrap()
                .lines
                .is_empty()
        );
        handle(&mut s, &Msg::Paste("x".into()));
        draw_at(&s, 120);
        handle(&mut s, &Msg::RefreshEditorPreview);
        assert_eq!(
            s.editor.rendered.borrow().as_ref().unwrap().revision,
            revision
        );
        draw_at(&s, 120);
        assert_ne!(
            s.editor.rendered.borrow().as_ref().unwrap().revision,
            revision
        );
    }
}
