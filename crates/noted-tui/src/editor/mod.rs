//! The pure core of the TUI editor (D34): a line buffer that keeps the loaded bytes and a grouped history.

pub mod buffer;
pub mod history;
pub mod motion;

pub mod highlight;
pub mod vim;

use buffer::{Buffer, Pos, normalize_paste};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use history::History;
use motion::{Motion, Range, at_display_col, display_col, motion, normal_pos, range};

/// The active input mode.
#[derive(Debug, Clone, PartialEq, Eq, Copy, Hash)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
}
/// An editor command for the containing view.
#[derive(Debug, Clone, PartialEq, Eq, Copy, Hash)]
pub enum Command {
    Save,
    Quit,
    SaveQuit,
    ForceQuit,
    Draft,
    Preview,
    Leave,
}
/// The result of processing editor input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    None,
    Changed,
    Command(Command),
    Message(String),
}
/// A text buffer and its modal editing state.
#[derive(Debug, Clone)]
pub struct Editor {
    buffer: Buffer,
    cursor: Pos,
    mode: Mode,
    vim: bool,
    modal: vim::Grammar,
    history: History,
    register: Register,
    anchor: Option<Pos>,
    wanted: Option<usize>,
    run: Option<Run>,
}

#[derive(Debug, Clone, Default)]
struct Register {
    text: String, // LF form, breaks between (not after) selected lines
    linewise: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Run {
    Type,
    Delete(KeyCode, KeyModifiers),
}
fn pos(line: usize, col: usize) -> Pos {
    Pos { line, col }
}
fn chars(a: Pos, b: Pos) -> Range {
    Range {
        from: a.min(b),
        to: a.max(b),
        lines: None,
    }
}
fn plain_char(key: KeyEvent) -> Option<char> {
    if let KeyCode::Char(c) = key.code
        && (key.modifiers - KeyModifiers::SHIFT).is_empty()
    {
        Some(c)
    } else {
        None
    }
}
impl Editor {
    /// Starts an editor on the supplied text.
    pub fn new(text: &str, vim: bool) -> Editor {
        Self {
            buffer: Buffer::new(text),
            cursor: Pos::default(),
            mode: if vim { Mode::Normal } else { Mode::Insert },
            vim,
            modal: Default::default(),
            history: Default::default(),
            register: Default::default(),
            anchor: None,
            wanted: None,
            run: None,
        }
    }
    /// Applies one key press with the last drawn page height.
    pub fn key(&mut self, key: KeyEvent, page: usize) -> Outcome {
        if key.kind == KeyEventKind::Release {
            return Outcome::None;
        }
        let before = self.buffer.revision();
        let command = match (key.modifiers, key.code) {
            (KeyModifiers::CONTROL, KeyCode::Char('s')) => Some(Command::Save),
            (KeyModifiers::CONTROL, KeyCode::Char('o')) => Some(Command::Draft),
            (KeyModifiers::NONE, KeyCode::F(2)) => Some(Command::Preview),
            _ => None,
        };
        if let Some(c) = command {
            self.end_run();
            self.modal.clear_pending();
            return Outcome::Command(c);
        }
        let out = if self.vim {
            self.modal_key(key, page.max(1))
        } else if key.code == KeyCode::Esc && key.modifiers.is_empty() {
            self.end_run();
            Outcome::Command(Command::Leave)
        } else {
            self.insert_key(key, page.max(1));
            Outcome::None
        };
        if out == Outcome::None && before != self.buffer.revision() {
            Outcome::Changed
        } else {
            out
        }
    }
    /// Inserts a paste after normalizing its line breaks.
    pub fn paste(&mut self, text: &str) -> Outcome {
        let text = normalize_paste(text);
        if self.modal.append_prompt(&text) || text.is_empty() {
            return Outcome::None;
        }
        let before = self.buffer.revision();
        self.end_run();
        self.history.begin(self.cursor);
        if self.vim {
            self.modal_paste(&text);
        } else {
            let r = self.selection().unwrap_or(chars(self.cursor, self.cursor));
            self.replace(r, &text);
        }
        self.history.end();
        if self.vim && self.mode == Mode::Insert {
            self.history.begin(self.cursor);
        }
        if before == self.buffer.revision() {
            Outcome::None
        } else {
            Outcome::Changed
        }
    }
    /// The editable text.
    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }
    /// The current cursor position.
    pub fn cursor(&self) -> Pos {
        self.cursor
    }
    /// The current editor mode.
    pub fn mode(&self) -> Mode {
        self.mode
    }
    /// The mode and pending command for the status line.
    pub fn status(&self) -> String {
        if !self.vim {
            return String::new();
        }
        self.modal.status(match self.mode {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
        })
    }
    /// The command or search currently being typed.
    pub fn command_line(&self) -> Option<&str> {
        self.modal.prompt.as_deref()
    }
    /// The active selection, if any.
    pub fn selection(&self) -> Option<Range> {
        let anchor = self.anchor?;
        let mut r = chars(anchor, self.cursor);
        match self.mode {
            Mode::VisualLine => Some(self.lines(r.from.line, r.to.line)),
            Mode::Visual => {
                r.to = self.step(r.to, true);
                Some(r)
            }
            _ => (r.from != r.to).then_some(r),
        }
    }
    fn lines(&self, first: usize, last: usize) -> Range {
        range(
            &self.buffer,
            pos(first, 0),
            Motion::Line(last.saturating_add(1)),
            1,
            None,
        )
    }
    fn step(&self, at: Pos, forward: bool) -> Pos {
        if forward && at.col == self.buffer.line(at.line).len() {
            return self.buffer.clamp(pos(at.line + 1, 0));
        }
        if !forward && at.col == 0 && at.line > 0 {
            return pos(at.line - 1, self.buffer.line(at.line - 1).len());
        }
        motion(
            &self.buffer,
            at,
            if forward { Motion::Right } else { Motion::Left },
            1,
            None,
        )
    }
    fn travel(&mut self, m: Motion, count: usize) {
        let mut dest = motion(
            &self.buffer,
            self.cursor,
            m,
            count,
            self.modal.search.as_deref(),
        );
        if matches!(m, Motion::Up | Motion::Down) {
            let wanted = *self
                .wanted
                .get_or_insert_with(|| display_col(&self.buffer, self.cursor));
            if dest.line != self.cursor.line {
                dest = at_display_col(&self.buffer, dest.line, wanted);
            }
        } else {
            self.wanted = (self.vim && m == Motion::LineEnd).then_some(usize::MAX);
        }
        self.cursor = if self.mode == Mode::Insert {
            dest
        } else {
            normal_pos(&self.buffer, dest)
        };
    }
    fn dest(&self, m: Motion) -> Pos {
        motion(&self.buffer, self.cursor, m, 1, None)
    }
    fn replace(&mut self, r: Range, text: &str) {
        self.cursor = self.history.edit(&mut self.buffer, r.from, r.to, text);
        self.anchor = None;
        self.wanted = None;
    }
    fn restore(&mut self, redo: bool, count: usize) {
        self.end_run();
        for _ in 0..count {
            let next = if redo {
                self.history.redo(&mut self.buffer)
            } else {
                self.history.undo(&mut self.buffer)
            };
            let Some(next) = next else { break };
            self.cursor = if self.mode == Mode::Insert {
                next
            } else {
                normal_pos(&self.buffer, next)
            };
        }
        self.anchor = None;
        self.wanted = None;
    }
    fn end_run(&mut self) {
        if self.run.take().is_some() {
            self.history.end();
        }
    }
    fn start_run(&mut self, run: Option<Run>) {
        if !self.vim && (run.is_none() || self.run != run) {
            self.history.begin(self.cursor);
            self.run = run;
        }
    }
    fn cut(&mut self, r: Range) {
        self.register = Register {
            text: self.buffer.slice(r.from, r.to),
            linewise: false,
        };
        self.replace(r, "");
    }
    fn insert_key(&mut self, key: KeyEvent, page: usize) {
        if let Some((m, count)) = movement(key, page, !self.vim) {
            self.end_run();
            if !self.vim && key.modifiers.contains(KeyModifiers::SHIFT) {
                self.anchor.get_or_insert(self.cursor);
            } else {
                self.anchor = None;
            }
            match m {
                Move::Motion(m) => self.travel(m, count),
                Move::Step(f) => {
                    self.cursor = self.step(self.cursor, f);
                    self.wanted = None;
                }
                Move::Paragraph(f) => {
                    self.cursor = self.paragraph(f);
                    self.wanted = None;
                }
                Move::Edge(last) => {
                    self.cursor = if last {
                        self.buffer.end()
                    } else {
                        Pos::default()
                    };
                    self.wanted = None;
                }
            }
            return;
        }
        if let Some(c) = plain_char(key) {
            if let Some(r) = self.selection() {
                self.start_run(None);
                self.cut(r);
                self.history.end();
            }
            self.start_run(Some(Run::Type));
            self.replace(chars(self.cursor, self.cursor), c.encode_utf8(&mut [0; 4]));
            return;
        }
        use KeyCode::*;
        let ctrl = KeyModifiers::CONTROL;
        let alt = KeyModifiers::ALT;
        let selected = self.selection();
        let bounds = selected.unwrap_or(chars(self.cursor, self.cursor));
        let (mods, code) = (key.modifiers, key.code);
        let plain = mods.is_empty();
        let other = !self.vim;
        match code {
            Enter if plain => self.single_insert(bounds, "\n"),
            Char('m') if other && mods == ctrl => self.single_insert(bounds, "\n"),
            Tab if plain => self.single_insert(
                bounds,
                &"    "[..4 - display_col(&self.buffer, bounds.from) % 4],
            ),
            Char('u' | 'r') if other && mods == ctrl => self.restore(code == Char('r'), 1),
            Char('y') if other && mods == ctrl => {
                let text = self.register.text.clone();
                self.single_insert(bounds, &text);
            }
            Char('x') if other && mods == ctrl => {
                self.end_run();
                if let Some(r) = selected {
                    self.start_run(None);
                    self.cut(r);
                    self.history.end();
                }
            }
            _ => {
                let dest = match code {
                    Backspace if plain => self.step(self.cursor, false),
                    Delete if plain => self.step(self.cursor, true),
                    Char('h') if other && mods == ctrl => self.step(self.cursor, false),
                    Char('d') if other && mods == ctrl => self.step(self.cursor, true),
                    Char('w') if other && mods == ctrl => self.dest(Motion::WordBack),
                    Backspace | Char('h') if other && mods == alt => self.dest(Motion::WordBack),
                    Delete | Char('d') if other && mods == alt => self.word_delete_end(),
                    Char('k') if other && mods == ctrl => {
                        let end = self.dest(Motion::LineEnd);
                        if end == self.cursor {
                            self.step(end, true)
                        } else {
                            end
                        }
                    }
                    Char('j') if other && mods == ctrl => {
                        let start = self.dest(Motion::LineStart);
                        if start == self.cursor {
                            self.step(start, false)
                        } else {
                            start
                        }
                    }
                    _ => {
                        self.end_run();
                        return;
                    }
                };
                let r = selected.unwrap_or(chars(self.cursor, dest));
                self.start_run(selected.is_none().then_some(Run::Delete(code, mods)));
                if r.from != r.to {
                    if self.vim {
                        self.replace(r, "");
                    } else {
                        self.cut(r);
                    }
                }
                if other && selected.is_some() {
                    self.history.end();
                }
            }
        }
    }
    fn single_insert(&mut self, r: Range, text: &str) {
        self.start_run(None);
        self.replace(r, text);
        if !self.vim {
            self.history.end();
        }
    }
    fn word_delete_end(&self) -> Pos {
        let at = if self.buffer.line(self.cursor.line)[self.cursor.col..]
            .chars()
            .next()
            .is_some_and(|c| !c.is_whitespace())
        {
            self.cursor
        } else {
            self.dest(Motion::WordNext)
        };
        motion::object(&self.buffer, at, motion::TextObject::InnerWord).map_or(at, |r| r.to)
    }
    fn paragraph(&self, forward: bool) -> Pos {
        let line = self.cursor.line;
        let head = |l: usize| {
            !self.buffer.line(l).is_empty() && (l == 0 || self.buffer.line(l - 1).is_empty())
        };
        if forward {
            (line + 1..self.buffer.line_count())
                .find(|&l| head(l))
                .map_or(self.buffer.end(), |l| pos(l, 0))
        } else {
            (0..=line)
                .rev()
                .find(|&l| pos(l, 0) < self.cursor && head(l))
                .map_or(Pos::default(), |l| pos(l, 0))
        }
    }
}
enum Move {
    Motion(Motion),
    Step(bool),
    Paragraph(bool),
    Edge(bool),
}
fn movement(key: KeyEvent, page: usize, aliases: bool) -> Option<(Move, usize)> {
    use KeyCode::*;
    let mods = key.modifiers - KeyModifiers::SHIFT;
    let c = KeyModifiers::CONTROL;
    let a = KeyModifiers::ALT;
    let code = key.code;
    let m = match (mods, code) {
        (KeyModifiers::NONE, Left) => Move::Step(false),
        (KeyModifiers::NONE, Right) => Move::Step(true),
        (KeyModifiers::NONE, Up) => Move::Motion(Motion::Up),
        (KeyModifiers::NONE, Down) => Move::Motion(Motion::Down),
        (KeyModifiers::NONE, Home) => Move::Motion(Motion::LineStart),
        (KeyModifiers::NONE, End) => Move::Motion(Motion::LineEnd),
        (KeyModifiers::NONE, PageUp) => return Some((Move::Motion(Motion::Up), page)),
        (KeyModifiers::NONE, PageDown) => return Some((Move::Motion(Motion::Down), page)),
        _ if !aliases => return None,
        (m, Char('b' | 'f')) if m == c => Move::Step(code == Char('f')),
        (m, Char('p' | 'n')) if m == c => Move::Motion(if code == Char('p') {
            Motion::Up
        } else {
            Motion::Down
        }),
        (m, Char('a')) if m == c => Move::Motion(Motion::LineStart),
        (m, Char('e')) if m == c => Move::Motion(Motion::LineEnd),
        (m, Char('b' | 'f')) if m == (c | a) => Move::Motion(if code == Char('b') {
            Motion::LineStart
        } else {
            Motion::LineEnd
        }),
        (m, Left) if m == c => Move::Motion(Motion::WordBack),
        (m, Right) if m == c => Move::Motion(Motion::WordNext),
        (m, Char('b' | 'f')) if m == a => Move::Motion(if code == Char('b') {
            Motion::WordBack
        } else {
            Motion::WordNext
        }),
        (m, Up | Down) if m == c => Move::Paragraph(code == Down),
        (m, Char('p' | '[' | 'n' | ']')) if m == a => {
            Move::Paragraph(matches!(code, Char('n' | ']')))
        }
        (m, Char('<' | '>')) if m == a => Move::Edge(code == Char('>')),
        (m, Char('p' | 'n')) if m == (c | a) => Move::Edge(code == Char('n')),
        (m, Char('v')) if m == a => return Some((Move::Motion(Motion::Up), page)),
        (m, Char('v')) if m == c => return Some((Move::Motion(Motion::Down), page)),
        _ => return None,
    };
    Some((m, 1))
}
