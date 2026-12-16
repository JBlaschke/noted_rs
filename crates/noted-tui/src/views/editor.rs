//! Edit the body of the loaded revision. Only the store worker writes the item or a draft.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::{Expect, Hash, ItemId, ops::ItemPatch};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
};
use ratatui_textarea::{TextArea, WrapMode};
use std::cell::RefCell;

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

#[derive(Debug, Clone)]
enum Save {
    Writing { leave: bool, retry: bool },
    Checking { leave: bool, submitted: String },
}

#[derive(Debug, Clone)]
struct Preview {
    width: u16,
    theme: Theme,
    lines: Vec<Line<'static>>,
}

/// The body editor and the revision against which it will save.
#[derive(Clone, Debug, Default)]
pub struct EditorState {
    target: Option<(ItemId, Hash)>,
    title: String,
    original: String,
    input: Option<TextArea<'static>>,
    crlf: bool,
    changed_elsewhere: bool,
    preview: bool,
    rendered: RefCell<Option<Preview>>,
    pub(crate) preview_pending: bool,
    save: Option<Save>,
}

impl EditorState {
    fn eol(&self) -> &'static str {
        if self.crlf { "\r\n" } else { "\n" }
    }

    fn dirty(&self) -> bool {
        self.input.as_ref().is_some_and(|input| {
            input
                .lines()
                .iter()
                .map(String::as_str)
                .ne(self.original.split(self.eol()))
        })
    }

    fn load(&mut self, body: &str, theme: Theme) {
        // `lines()` would drop the final empty line. With mixed endings retain the
        // literal CR on the lines that have it; new lines then use LF.
        self.crlf = body.contains("\r\n")
            && body
                .split_inclusive('\n')
                .filter(|s| s.ends_with('\n'))
                .all(|s| s.ends_with("\r\n"));
        let mut input = TextArea::new(body.split(self.eol()).map(str::to_owned).collect());
        input.set_wrap_mode(WrapMode::WordOrGlyph);
        input.set_cursor_line_style(Style::default());
        input.set_cursor_style(
            theme
                .accent()
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
        );
        input.set_selection_style(Style::default().add_modifier(Modifier::UNDERLINED));
        self.input = Some(input);
        self.original = body.to_owned();
    }

    fn write(&mut self, id: ItemId, hash: Hash, body: String, leave: bool, retry: bool) -> Effect {
        self.save = Some(Save::Writing { leave, retry });
        Effect::Op {
            owner: OWNER,
            request: Box::new(OpRequest::Update {
                id,
                patch: ItemPatch {
                    body: Some(body),
                    ..Default::default()
                },
                expect: Expect::Hash(hash),
            }),
        }
    }

    fn submit(&mut self, leave: bool) -> Vec<Effect> {
        let Some((id, hash)) = self.target else {
            return vec![];
        };
        if self.save.is_some() {
            return vec![];
        }
        match unsaved_text(self) {
            Some(text) => vec![self.write(id, hash, text, leave, false)],
            None if leave => self.leave(),
            None => vec![],
        }
    }

    fn leave(&mut self) -> Vec<Effect> {
        *self = Self::default();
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
        state.shared.message = Some(Message::error(
            "body changed elsewhere; text kept here (ctrl-o writes a draft)",
        ));
    } else {
        ed.changed_elsewhere = ed.target != Some((reply.id, detail.hash));
        ed.target = Some((reply.id, detail.hash));
        ed.title.clone_from(&detail.item.title);
        ed.load(&detail.item.body, state.shared.theme);
    }
    vec![]
}

fn saved(state: &mut State, reply: &OpDone) -> Vec<Effect> {
    let ed = &mut state.editor;
    let OpRequest::Update { id, patch, .. } = &reply.request else {
        return vec![];
    };
    let Some(Save::Writing { leave, retry }) = ed.save.take() else {
        return vec![];
    };
    let Some(body) = &patch.body else {
        return vec![];
    };
    match &reply.result {
        Ok(ok) => {
            if let Some(hash) = ok.changes.first().and_then(|change| change.hash) {
                ed.target = Some((*id, hash));
                ed.original.clone_from(body);
                ed.changed_elsewhere = false;
                state.shared.message = Some(Message::info("body saved"));
                // Typing can continue while the worker is saving.
                if leave && !ed.dirty() {
                    return ed.leave();
                }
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
        Err(err) => state.shared.message = Some(Message::error(&err.message)),
    }
    vec![]
}

fn key(state: &mut State, key: KeyEvent) -> Vec<Effect> {
    let ed = &mut state.editor;
    match (key.code, key.modifiers) {
        (KeyCode::Esc, _) if ed.save.is_some() => {
            state.shared.message = Some(Message::notice("saving body"))
        }
        (KeyCode::Esc, _) if ed.dirty() => {
            state.prompt = Some(Prompt::choice(
                OWNER,
                LEAVE,
                "Unsaved body",
                vec!["Save".into(), "Discard".into(), "Keep editing".into()],
                2,
            ))
        }
        (KeyCode::Esc, _) => return ed.leave(),
        (KeyCode::Char('s'), KeyModifiers::CONTROL) => return ed.submit(false),
        (KeyCode::Char('o'), KeyModifiers::CONTROL) => {
            return unsaved_text(ed)
                .map(Effect::WriteDraft)
                .into_iter()
                .collect();
        }
        (KeyCode::F(2), _) => {
            ed.preview = !ed.preview;
            ed.rendered.take();
            ed.preview_pending = false;
        }
        _ => {
            if let Some(input) = &mut ed.input {
                ed.preview_pending |= input.input(key) && ed.preview;
            }
        }
    }
    vec![]
}

/// Handle editor input and store replies.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    let ed = &mut state.editor;
    Some(match msg {
        Msg::OpenEditor(id, hash) => {
            *ed = EditorState {
                target: Some((*id, *hash)),
                ..Default::default()
            };
            vec![Effect::LoadItem(*id)]
        }
        _ if state.view != OWNER => return None,
        Msg::Key(k) => key(state, *k),
        Msg::Paste(text) => {
            if let Some(input) = &mut ed.input {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                ed.preview_pending |= input.insert_str(text) && ed.preview;
            }
            vec![]
        }
        Msg::ItemLoaded(reply) if ed.target.is_some_and(|(id, _)| id == reply.id) => {
            loaded(state, reply)
        }
        Msg::Reloaded(snapshot) => {
            ed.rendered.take(); // Link labels resolve against the new index.
            if let Some((id, hash)) = ed.target {
                ed.changed_elsewhere = snapshot.index.get(&id).map(|e| e.hash) != Some(hash);
            }
            vec![]
        }
        Msg::RefreshEditorPreview => {
            ed.rendered.take();
            ed.preview_pending = false;
            vec![]
        }
        Msg::OpDone(reply) if reply.owner == OWNER => saved(state, reply),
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
        frame.render_widget(theme.composer("Loading body"), area);
        return;
    };
    let split = ed.preview && frame.area().width >= 100;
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
    let room = usize::from(width).saturating_sub(2 + Line::from(mark).width() + changed.len());
    let title = format!("{}{}{}", theme.truncate(&ed.title, room), mark, changed);
    let cursor = input.cursor();
    let position = Line::styled(
        format!("line {} col {}", cursor.0 + 1, cursor.1 + 1),
        theme.dim(),
    )
    .right_aligned();
    let composer = theme.composer(&title).title_bottom(position);
    let inner = composer.inner(pane);
    frame.render_widget(composer, pane);
    if (!ed.preview || split) && !inner.is_empty() {
        frame.render_widget(input, inner);
    }
    if ed.preview {
        let preview = if split {
            Rect::new(
                pane.right().saturating_add(1),
                area.y,
                area.width.saturating_sub(width + 1),
                area.height,
            )
        } else {
            inner
        };
        frame.render_widget(theme.heading("Preview", None, false), preview);
        let rows = Rect::new(
            preview.x,
            preview.y.saturating_add(1),
            preview.width,
            preview.height.saturating_sub(1),
        );
        if !rows.is_empty() {
            let mut cache = ed.rendered.borrow_mut();
            if cache
                .as_ref()
                .is_some_and(|p| p.width != rows.width || p.theme != theme)
            {
                *cache = None;
            }
            let preview = cache.get_or_insert_with(|| Preview {
                width: rows.width,
                theme,
                lines: markdown::render(
                    &input.lines().join("\n"),
                    &state.shared.index,
                    &theme,
                    rows.width,
                    &mut state.shared.budget(),
                ),
            });
            let height = usize::from(rows.height);
            let last = preview.lines.len().saturating_sub(height);
            let top = cursor.0.saturating_sub(height - 1).min(last);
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
pub fn hints(_: &State) -> Vec<(&'static str, &'static str)> {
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
    (state.dirty() || state.save.is_some()).then(|| input.lines().join(state.eol()))
}

/// Whether this view binds the action.
pub fn offers(_state: &State, action: crate::keymap::Action) -> bool {
    // v1.1 adapter: WP-116a replaces this body.
    crate::keymap::BINDINGS.iter().any(|binding| binding.action == action && matches!(binding.scope, crate::keymap::Scope::Views(views) if views.contains(&ViewId::Editor)))
}
