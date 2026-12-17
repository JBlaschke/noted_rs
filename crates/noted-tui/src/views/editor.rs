//! Edit the body of the loaded revision. Only the store worker writes the item or a draft.

use crate::editor::{Command, Editor, Mode, Outcome, highlight::HighlightCache};
use crate::widgets::panel::Panel;
use noted_core::limits::HIGHLIGHT_MAX_LINE_BYTES;
use noted_core::{Expect, Hash, ItemId, ops::ItemPatch};
use ratatui::{Frame, layout::Rect, text::Line};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fmt,
};

use crate::{
    Effect, Msg, State, ViewId,
    app::{ItemLoaded, Message, OpDone, OpRequest},
    theme::Theme,
    widgets::{
        markdown,
        prompt::{Answer, Prompt},
    },
};

const OWNER: ViewId = ViewId::Editor;
const LEAVE: &str = "leave-editor";
const SAVING: &str = "saving body";
const CHECK_ABANDONED: &str = "body not saved; it changed elsewhere and the editor was left";
const QUEUED_ABANDONED: &str =
    "later body changes not saved; the editor was left before they were sent";

#[derive(Debug, Clone)]
enum Save {
    Writing {
        request: Box<OpRequest>,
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
    target: ItemId,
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

/// The body editor and the revision against which it will save.
#[derive(Clone, Debug, Default)]
pub struct EditorState {
    // The local worker is FIFO; its ItemLoaded replies carry an id but no requester.
    pub(crate) opening: u64,
    reads: VecDeque<(ItemId, Option<u64>)>,
    writes: VecDeque<u64>,
    // The opening whose `saving body` notice was last shown, and the dismissal message to show.
    saving_shown: Option<u64>,
    abandoned: Option<&'static str>,
    target: Option<(ItemId, Hash)>,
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

    pub(crate) fn observe_read(&mut self, id: ItemId, opening: Option<u64>) {
        self.reads.push_back((id, opening));
    }

    fn requested_read(&mut self, id: ItemId) -> bool {
        let Some(i) = self.reads.iter().position(|(item, _)| *item == id) else {
            return false;
        };
        self.reads.remove(i) == Some((id, Some(self.opening)))
    }

    // What an explicit save of this opening can no longer do once the opening is dismissed.
    fn abandoned_save(&self) -> Option<&'static str> {
        match &self.save {
            Some(Save::Checking { .. }) => Some(CHECK_ABANDONED),
            Some(Save::Writing { request, .. }) => {
                let sent = match &**request {
                    OpRequest::Update { patch, .. } => patch.body.as_deref(),
                    _ => None,
                };
                self.following
                    .iter()
                    .any(|next| Some(next.text.as_str()) != sent)
                    .then_some(QUEUED_ABANDONED)
            }
            None => None,
        }
    }

    fn reset(&mut self) {
        *self = Self {
            opening: self.opening.wrapping_add(1),
            reads: std::mem::take(&mut self.reads),
            writes: std::mem::take(&mut self.writes),
            saving_shown: self.saving_shown,
            abandoned: self.abandoned_save().or(self.abandoned),
            hide_wide_preview: self.hide_wide_preview,
            ..Default::default()
        };
    }

    fn write(&mut self, id: ItemId, hash: Hash, body: String, leave: bool, retry: bool) -> Effect {
        let request = Box::new(OpRequest::Update {
            id,
            patch: ItemPatch {
                body: Some(body),
                ..Default::default()
            },
            expect: Expect::Hash(hash),
        });
        self.writes.push_back(self.opening);
        self.save = Some(Save::Writing {
            request: request.clone(),
            leave,
            retry,
        });
        Effect::Op {
            owner: OWNER,
            request,
        }
    }

    fn submit(&mut self, leave: bool) -> Vec<Effect> {
        let Some((id, hash)) = self.target else {
            return vec![];
        };
        if self.save.is_some() {
            if let Some(input) = &self.input {
                let text = input.editor.buffer().text();
                if let Some(last) = self.following.back_mut().filter(|last| last.text == text) {
                    last.leave |= leave;
                } else {
                    self.following.push_back(SaveIntent { text, leave });
                }
            }
            return vec![];
        }
        match unsaved_text(self) {
            Some(text) => vec![self.write(id, hash, text, leave, false)],
            None if leave => self.leave(),
            None => vec![],
        }
    }

    fn leave(&mut self) -> Vec<Effect> {
        self.reset();
        vec![Effect::Msg(Box::new(Msg::Back))]
    }
}

fn loaded(state: &mut State, reply: &ItemLoaded) -> Vec<Effect> {
    let ed = &mut state.editor;
    if ed.input.is_some() && !matches!(ed.save, Some(Save::Checking { .. })) {
        return vec![];
    }
    let detail = match &reply.result {
        Ok(detail) => detail,
        Err(error) => {
            ed.save = None;
            ed.following.clear();
            state.shared.message = Some(Message::error(error));
            return if ed.input.is_none() {
                ed.leave()
            } else {
                vec![]
            };
        }
    };
    if let Some(Save::Checking { leave, submitted }) = ed.save.take() {
        if detail.item.body == ed.original {
            return vec![ed.write(reply.id, detail.hash, submitted, leave, true)];
        }
        ed.following.clear();
        state.shared.message = Some(Message::error(
            "body changed elsewhere; text kept here (ctrl-o writes a draft)",
        ));
    } else {
        ed.changed_elsewhere = ed.target != Some((reply.id, detail.hash));
        ed.target = Some((reply.id, detail.hash));
        ed.title.clone_from(&detail.item.title);
        ed.original.clone_from(&detail.item.body);
        ed.input = Some(Source::new(Editor::new(&ed.original, state.shared.vim)));
    }
    vec![]
}

pub(crate) fn is_body_write(reply: &OpDone) -> bool {
    reply.owner == OWNER
        && matches!(&reply.request, OpRequest::Update { patch, .. } if patch.body.is_some())
}

fn saved(state: &mut State, reply: &OpDone) -> Vec<Effect> {
    let ed = &mut state.editor;
    let OpRequest::Update { id, patch, .. } = &reply.request else {
        return vec![];
    };
    let Some(Save::Writing {
        request,
        leave,
        retry,
    }) = &ed.save
    else {
        return vec![];
    };
    if **request != reply.request {
        ed.save = None;
        ed.following.clear();
        state.shared.message = Some(Message::error(
            "save not confirmed; text kept here (ctrl-o writes a draft)",
        ));
        return vec![];
    }
    let (leave, retry) = (*leave, *retry);
    ed.save = None;
    let Some(body) = &patch.body else {
        return vec![];
    };
    match &reply.result {
        Ok(ok) => {
            let hash = match ok.changes.as_slice() {
                [change] if change.path == noted_core::DocPath::item(id) => change.hash,
                _ => None,
            };
            let Some(hash) = hash else {
                ed.following.clear();
                state.shared.message = Some(Message::error(
                    "save not confirmed; text kept here (ctrl-o writes a draft)",
                ));
                return vec![];
            };
            ed.target = Some((*id, hash));
            ed.original.clone_from(body);
            ed.changed_elsewhere = false;
            state.shared.message = Some(Message::info("body saved"));
            let mut leave = leave;
            while let Some(next) = ed.following.pop_front() {
                if next.text != *body {
                    return vec![ed.write(*id, hash, next.text, next.leave, false)];
                }
                leave |= next.leave;
            }
            if leave && !ed.dirty() {
                return ed.leave();
            }
        }
        Err(err) if err.stale && !retry => {
            ed.changed_elsewhere = true;
            ed.save = Some(Save::Checking {
                leave,
                submitted: body.clone(),
            });
            return vec![Effect::LoadItem(*id)];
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
        Outcome::Command(Command::Save) => return ed.submit(false),
        Outcome::Command(Command::SaveQuit) => return ed.submit(true),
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
            state.shared.message = Some(Message::notice(SAVING));
        }
        Outcome::Command(Command::Quit) if ed.dirty() => {
            state.shared.message =
                Some(Message::notice("unsaved changes · :w saves · :q! discards"));
        }
        Outcome::Command(Command::Leave) if ed.dirty() => {
            state.prompt = Some(Prompt::choice(
                OWNER,
                LEAVE,
                "Unsaved body",
                vec!["Save".into(), "Discard".into(), "Keep editing".into()],
                2,
            ));
        }
        Outcome::Command(Command::Quit | Command::Leave | Command::ForceQuit) => return ed.leave(),
    }
    vec![]
}

// The opening that wrote is gone: report a refusal, and settle only its own `saving body`.
fn dismissed_reply(state: &mut State, opening: Option<u64>, reply: &OpDone) {
    let message = &mut state.shared.message;
    match &reply.result {
        Err(err) => {
            *message = Some(Message::error(format!(
                "earlier body save failed: {}",
                err.message
            )));
        }
        Ok(_) => {
            if opening.is_some()
                && state.editor.saving_shown == opening
                && message.as_ref() == Some(&Message::notice(SAVING))
            {
                *message = Some(Message::info("body saved"));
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
        Msg::OpenEditor(id, hash) => {
            ed.reset();
            ed.target = Some((*id, *hash));
            vec![Effect::LoadItem(*id)]
        }
        Msg::ItemLoaded(reply) => {
            if ed.requested_read(reply.id) && state.view == OWNER {
                loaded(state, reply)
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
                    ed.leave()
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
            if let Some((id, hash)) = ed.target {
                ed.changed_elsewhere = snapshot.index.get(&id).map(|e| e.hash) != Some(hash);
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
            Answer::Choice(0) => ed.submit(true),
            Answer::Choice(1) => ed.leave(),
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
        Panel::new("Loading body", None, true).draw(&theme, frame, area);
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
    let room = usize::from(width).saturating_sub(4 + Line::from(mark).width() + changed.len());
    let title = format!("{}{}{}", theme.truncate(&ed.title, room), mark, changed);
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
            && let Some((target, _)) = ed.target
        {
            let mut cache = ed.rendered.borrow_mut();
            let revision = buffer.revision();
            let seq = state.shared.seq;
            if cache.as_ref().is_some_and(|p| {
                p.target != target
                    || p.revision != revision
                    || p.seq != seq
                    || p.width != rows.width
                    || p.theme != theme
            }) {
                *cache = None;
            }
            let preview = cache.get_or_insert_with(|| Preview {
                target,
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
