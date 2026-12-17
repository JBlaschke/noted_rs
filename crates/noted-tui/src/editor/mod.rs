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
    crlf: bool,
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
        let buffer = Buffer::new(text);
        // The first logical line ends at the separator Buffer chose for this session.
        let crlf = text.as_bytes().get(buffer.line(0).len()) == Some(&b'\r');
        Self {
            buffer,
            crlf,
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
                Move::Word(forward) => {
                    self.cursor = self.plain_word(forward, false);
                    self.wanted = None;
                }
                Move::Paragraph(f) => {
                    self.cursor = self.same_character_column(self.paragraph_line(f));
                    self.wanted = None;
                }
                Move::Edge(last) => {
                    self.cursor =
                        self.same_character_column(if last { self.buffer.end().line } else { 0 });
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
                    Char('w') if other && mods == ctrl => self.plain_word(false, true),
                    Backspace | Char('h') if other && mods == alt => self.plain_word(false, true),
                    Delete | Char('d') if other && mods == alt => self.plain_word(true, true),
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
    // The nonmodal table uses v1.1 word boundaries: ASCII punctuation other than '_'
    // is a class of its own, and a deletion crosses a break only from the line edge.
    fn plain_word(&self, forward: bool, deleting: bool) -> Pos {
        #[derive(PartialEq, Copy, Clone)]
        enum Part {
            Space,
            Punctuation,
            Word,
        }
        let part = |c: char| {
            if c.is_whitespace() {
                Part::Space
            } else if c.is_ascii_punctuation() && c != '_' {
                Part::Punctuation
            } else {
                Part::Word
            }
        };
        let at = self.cursor;
        let line = self.buffer.line(at.line);
        if forward {
            let mut iter = line[at.col..].char_indices();
            if let Some((_, c)) = iter.next() {
                let mut prev = part(c);
                for (offset, c) in iter {
                    let next = part(c);
                    if prev != next && (if deleting { prev } else { next }) != Part::Space {
                        return pos(at.line, at.col + offset);
                    }
                    prev = next;
                }
                if deleting {
                    return pos(at.line, line.len());
                }
            }
            self.step(pos(at.line, line.len()), true)
        } else {
            let prefix = line[..at.col].trim_end();
            if let Some(c) = prefix.chars().next_back() {
                let kind = part(c);
                return pos(at.line, prefix.trim_end_matches(|c| part(c) == kind).len());
            }
            if deleting && at.col > 0 {
                pos(at.line, 0)
            } else {
                self.step(pos(at.line, 0), false)
            }
        }
    }
    fn same_character_column(&self, line: usize) -> Pos {
        let column = self.buffer.line(self.cursor.line)[..self.cursor.col]
            .chars()
            .count();
        let text = self.buffer.line(line);
        pos(
            line,
            text.char_indices()
                .nth(column)
                .map_or(text.len(), |(offset, _)| offset),
        )
    }
    fn paragraph_line(&self, forward: bool) -> usize {
        let line = self.cursor.line;
        let head = |l: usize| {
            !self.buffer.line(l).is_empty() && (l == 0 || self.buffer.line(l - 1).is_empty())
        };
        if forward {
            (line + 1..self.buffer.line_count())
                .find(|&l| head(l))
                .unwrap_or(self.buffer.end().line)
        } else {
            (0..line).rev().find(|&l| head(l)).unwrap_or(0)
        }
    }
}
enum Move {
    Motion(Motion),
    Step(bool),
    Word(bool),
    Paragraph(bool),
    Edge(bool),
}
fn movement(key: KeyEvent, page: usize, aliases: bool) -> Option<(Move, usize)> {
    use KeyCode::*;
    let mods = key.modifiers - KeyModifiers::SHIFT;
    let c = KeyModifiers::CONTROL;
    let a = KeyModifiers::ALT;
    // Enhanced keyboard protocols may report the shifted scalar in a modified chord.
    let code = match key.code {
        Char(ch) if aliases && !mods.is_empty() && key.modifiers.contains(KeyModifiers::SHIFT) => {
            Char(ch.to_ascii_lowercase())
        }
        code => code,
    };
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
        (m, Left | Right) if m == c => Move::Word(code == Right),
        (m, Char('b' | 'f')) if m == a => Move::Word(code == Char('f')),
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

#[cfg(test)]
mod tests {
    use super::*;
    use Mode::{Insert as I, Normal as N, Visual as V, VisualLine as VL};

    // A bar marks a UTF-8 insertion position, even in the empty line after a final break.
    fn marked(text: &str) -> (String, Pos) {
        let (left, right) = text.split_once('|').expect("missing cursor");
        let whole = format!("{left}{right}");
        let line = left.bytes().filter(|b| *b == b'\n').count();
        let col = left.rsplit('\n').next().unwrap().len();
        (whole, pos(line, col))
    }
    fn special(s: &str) -> KeyEvent {
        use KeyCode::*;
        let mut parts = s.split('-');
        let mut mods = KeyModifiers::NONE;
        let name = parts.next_back().unwrap();
        for m in parts {
            mods |= match m {
                "C" => KeyModifiers::CONTROL,
                "A" => KeyModifiers::ALT,
                "S" => KeyModifiers::SHIFT,
                _ => panic!("unknown modifier {m}"),
            };
        }
        let code = match name {
            "Left" => Left,
            "Right" => Right,
            "Down" => Down,
            "Up" => Up,
            "PgDn" => PageDown,
            "PgUp" => PageUp,
            "Home" => Home,
            "End" => End,
            "Enter" => Enter,
            "BS" => Backspace,
            "Del" => Delete,
            "Esc" => Esc,
            "Tab" => Tab,
            "F2" => F(2),
            "lt" => Char('<'),
            "gt" => Char('>'),
            s if s.chars().count() == 1 => Char(s.chars().next().unwrap()),
            _ => panic!("unknown key {name}"),
        };
        KeyEvent::new(code, mods)
    }
    fn keys(e: &mut Editor, mut s: &str, page: usize) -> Outcome {
        let mut out = Outcome::None;
        while !s.is_empty() {
            if let Some(rest) = s.strip_prefix('<') {
                let (name, rest) = rest.split_once('>').unwrap();
                out = if name == "paste" {
                    e.paste("λ\r\n\0\rX")
                } else {
                    e.key(special(name), page)
                };
                s = rest;
            } else {
                let c = s.chars().next().unwrap();
                out = e.key(KeyEvent::from(KeyCode::Char(c)), page);
                s = &s[c.len_utf8()..];
            }
        }
        out
    }
    // Expected register: leading '=' denotes whole logical lines (so '=' alone is an empty line).
    type Row<'a> = (&'a str, &'a str, &'a str, Mode, &'a str);
    fn table(vim: bool, rows: &[Row<'_>]) {
        for &(start, input, end, mode, register) in rows {
            let (text, at) = marked(start);
            let mut e = Editor::new(&text, vim);
            e.cursor = at;
            keys(&mut e, input, 10);
            let expected = marked(end);
            assert_eq!(
                (
                    e.buffer().text(),
                    e.cursor(),
                    e.mode(),
                    e.register.text.as_str(),
                    e.register.linewise
                ),
                (
                    expected.0,
                    expected.1,
                    mode,
                    register.strip_prefix('=').unwrap_or(register),
                    register.starts_with('=')
                ),
                "from {start:?} with {input}"
            );
        }
    }

    #[test]
    fn vim_key_table() {
        table(
            true,
            &[
                ("a|bc\nz\nabc", "jkjj", "abc\nz\na|bc", N, ""),
                ("|abc", "hl<Right><Left>", "a|bc", N, ""),
                ("a|bc\nx", "<Down><Up>", "a|bc\nx", N, ""),
                ("|one two", "web", "one |two", N, ""),
                ("  a|bc", "0^$<Home><End>", "  ab|c", N, ""),
                ("|a\n  b\n", "G", "a\n  b\n|", N, ""),
                ("|a\n  b\n", "Ggg2G", "a\n  |b\n", N, ""),
                ("|abcdef", "12l", "abcde|f", N, ""),
                (" |a", "i123<Esc>", " 12|3a", N, ""),
                (" |a", "a1<Esc>", " a|1", N, ""),
                ("  a|b", "I1<Esc>", "  |1ab", N, ""),
                ("  |ab", "A1<Esc>", "  ab|1", N, ""),
                ("a\n|", "o", "a\n\n|", I, ""),
                ("|a", "O", "|\na", I, ""),
                ("|λa", "x", "|a", N, "λ"),
                ("a\n|", "dd", "|a", N, "="),
                ("|a", "dd", "|", N, "=a"),
                ("a\n|bc", "ccX<Esc>", "a\n|X", N, "=bc"),
                ("|a\nb", "ccX<Esc>", "|X\nb", N, "=a"),
                ("a|bc", "D", "|a", N, "bc"),
                ("a|bc", "C1<Esc>", "a|1", N, "bc"),
                ("|one two three", "dw", "|two three", N, "one "),
                ("|abc", "d$", "|", N, "abc"),
                ("|a\nb\nc", "dG", "|", N, "=a\nb\nc"),
                ("|a\nb\nc", "2d2d", "|", N, "=a\nb\nc"),
                ("|a b cc dd", "cwX<Esc>", "|X b cc dd", N, "a"),
                ("|a b cc dd", "c2wX<Esc>", "|X cc dd", N, "a b"),
                ("|a b cc dd", "ceX<Esc>", "|X cc dd", N, "a b"),
                ("ca|t bat song", "cwX<Esc>", "ca|X bat song", N, "t"),
                ("a|  b", "cwX<Esc>", "a|Xb", N, "  "),
                ("head\n|tail\n", "yw", "head\n|tail\n", N, "tail"),
                ("head\n|tail\n", "y2w", "head\n|tail\n", N, "=tail"),
                ("head\n|tail\n", "d2w", "head\n|", N, "=tail"),
                ("|a  ", "yiwldaw", "a|  ", N, "a"),
                ("a\n|b\n", "de", "a\n|", N, "b\n"),
                ("a\n|b\n", "ye", "a\n|b\n", N, "b\n"),
                ("a\n|b\n", "ce", "a\n|", I, "b\n"),
                ("a |word b", "daw", "a |b", N, "word "),
                ("a|  b", "diw", "a|b", N, "  "),
                ("a\n |b\n\nc", "dip", "|\nc", N, "=a\n b"),
                ("a\n|", "yyP", "a\n|\n", N, "="),
                ("|a\n", "yyGp", "a\n\n|a", N, "=a"),
                ("|ab", "ylp", "a|ab", N, "a"),
                ("|ab", "ylP", "|aab", N, "a"),
                ("|abc", "xu<C-r>", "|bc", N, "a"),
                ("|abcde", "2x1.", "|de", N, "c"),
                ("|one two", "ciw1<Esc>w.", "1 |1", N, "two"),
                ("|abc", "vl", "a|bc", V, ""),
                ("|a\nb", "vVj", "a\n|b", VL, ""),
                ("|abc", "vld", "|c", N, "ab"),
                ("|abc", "vlx", "|c", N, "ab"),
                ("|abc", "vlc1<Esc>", "|1c", N, "ab"),
                ("|a\nb\n", "Vjy", "|a\nb\n", N, "=a\nb"),
                ("|abc", "vVvvV<Esc>", "|abc", N, ""),
                ("|λbanana", "3/ana<Enter>2nN", "λban|ana", N, ""),
                ("|a cat b cat", "2d/cat<Enter>", "|cat", N, "a cat b "),
                ("|abc", "23d<Esc>l", "a|bc", N, ""),
                ("|abc", "23dzl", "a|bc", N, ""),
                (
                    "|abc",
                    "i<Tab>1<BS><Del><End><Enter>z<Home><Right><Left><Up><Down>",
                    "    bc\n|z",
                    I,
                    "",
                ),
                ("|ab", "<paste>", "aλ\n\0\n|Xb", N, ""),
                ("|ab", "vl<paste>", "abλ\n\0\n|X", N, ""),
                ("|ab", "i<paste>", "λ\n\0\nX|ab", I, ""),
                (
                    "|a",
                    ":w<Enter>:q<Enter>:wq<Enter>:x<Enter>:q!<Enter>:x<Esc>",
                    "|a",
                    N,
                    "",
                ),
                ("|a", "<C-s><C-o><F2>", "|a", N, ""),
            ],
        );
        for (start, key, end) in [
            ("\"|ok\"", "di\"", "\"|\""),
            ("'|ok'", "di'", "'|'"),
            ("`|ok`", "di`", "`|`"),
            ("(|ok)", "di(", "(|)"),
            ("(|ok)", "di)", "(|)"),
            ("(|ok)", "dib", "(|)"),
        ] {
            table(true, &[(start, key, end, N, "ok")]);
        }
    }

    #[test]
    fn nonmodal_key_table() {
        table(
            false,
            &[
                ("|a", "q1/<Enter><C-m><Tab>", "q1/\n\n    |a", I, ""),
                (
                    "|a\nb",
                    "<Right><C-b><C-f><Down><C-p><C-n><Up><Left>",
                    "|a\nb",
                    I,
                    "",
                ),
                ("a|b", "<Home><End><C-a><C-e><C-A-b><C-A-f>", "ab|", I, ""),
                ("|one two", "<C-Right><A-b><A-f><C-Left>", "|one two", I, ""),
                (
                    "|a\n\nb",
                    "<C-Down><C-Up><A-n><A-p><A-]><A-[>",
                    "|a\n\nb",
                    I,
                    "",
                ),
                ("|a\nb", "<A-gt><A-lt><C-A-n><C-A-p>", "|a\nb", I, ""),
                ("|123", "<S-Right><S-Right>x<C-u>", "|3", I, "12"),
                ("|123", "<S-Right><S-Right>x<C-u><C-u>", "12|3", I, "12"),
                ("a|bcd", "<BS><Del><C-d><Right><C-h>", "|", I, "d"),
                ("one |two", "<C-w>", "|two", I, "one "),
                ("one |two", "<A-h>", "|two", I, "one "),
                ("one |two", "<A-BS>", "|two", I, "one "),
                ("|one two", "<A-d>", "| two", I, "one"),
                ("|one two", "<A-Del>", "| two", I, "one"),
                ("a|bc\nz", "<C-k>", "a|\nz", I, "bc"),
                ("ab|c", "<C-j>", "|c", I, "ab"),
                (
                    "|abcd",
                    "<S-Right><S-Right><C-x><End><C-y>",
                    "cdab|",
                    I,
                    "ab",
                ),
                ("|abc", "λz<Left>中<C-u>", "λ|zabc", I, ""),
                ("|abc", "λz<Left>中<C-u><C-u>", "|abc", I, ""),
                ("|abc", "x<C-u><C-r>", "x|abc", I, ""),
                ("|a", "<C-s><C-o><F2><Esc>", "|a", I, ""),
                ("a|\r\nb", "<paste>", "aλ\r\n\0\r\nX|\r\nb", I, ""),
            ],
        );
    }

    #[test]
    fn pages_use_the_supplied_height() {
        let text = "a\n".repeat(70);
        for (vim, setup, down, up, mode) in [
            (true, "", "<PgDn>", "<PgUp>", N),
            (true, "i", "<PgDn>", "<PgUp>", I),
            (false, "", "<PgDn>", "<PgUp>", I),
            (false, "", "<C-v>", "<A-v>", I),
        ] {
            for page in [10, 30] {
                let mut e = Editor::new(&text, vim);
                keys(&mut e, setup, page);
                keys(&mut e, down, page);
                assert_eq!(e.cursor(), pos(page, 0));
                keys(&mut e, up, page);
                assert_eq!(
                    (e.cursor(), e.mode(), e.buffer.text(), e.register.text),
                    (Pos::default(), mode, text.clone(), String::new())
                );
            }
        }
    }

    #[test]
    fn counted_objects_and_repeat_at_new_cursor() {
        table(
            true,
            &[
                ("|a b c d e f", "2d2w", "|e f", N, "a b c d "),
                ("(foo(x)(|yz)!)", "2dib", "(|)", N, "foo(x)(yz)!"),
                ("'|yz'!", "2di'", "|!", N, "'yz'"),
                ("|foo\n", "2yip", "|foo\n", N, "=foo\n"),
                ("|abc\ndef", "2yiw", "|abc\ndef", N, "abc\n"),
                ("|xy", "3ia<Esc>l2.", "aaaa|axy", N, ""),
                ("|abc", "i<Tab><Esc>$.", "    ab   | c", N, ""),
                ("a\n|b", "2oλ<Esc>", "a\nb\nλ\n|λ", N, ""),
                ("|abcdef", "vlx.", "|ef", N, "cd"),
                ("|xfoo yfoo", "d/foo<Enter>w.", "foo |foo", N, "y"),
            ],
        );
    }

    #[test]
    fn visual_repeat_clips_forward_at_eof() {
        table(
            true,
            &[
                ("|abcd\n1234\nwxyzabcd", "vjxG5l.", "234\nwxyz|a", N, "bcd"),
                (
                    "|abcd\n1234\nwxyzαβγ",
                    "vjcX<Esc>G5l.",
                    "X234\nwxyzα|X",
                    N,
                    "βγ",
                ),
                ("|abcd\n1234\n", "vjxG.", "234\n|", N, "abcd\n1"),
                ("|abcd\n1234\nαβ\nγδ", "vjx2G.", "234\n|δ", N, "αβ\nγ"),
            ],
        );
    }

    #[test]
    fn insert_repeat_ignores_clipped_moves_and_equivalent_wanted_cells() {
        table(
            true,
            &[
                ("|abcd\nwxyz", "2li<Up>X<Esc>2G2l.", "abXcd\nwx|Xyz", N, ""),
                (
                    "|abcd\nwxyz",
                    "2G2li<Down>X<Esc>gg2l.",
                    "ab|Xcd\nwxXyz",
                    N,
                    "",
                ),
                (
                    "|\t猫ab\n\t魚cd",
                    "2li<PgUp>X<Esc>2G02l.",
                    "\t猫Xab\n\t魚|Xcd",
                    N,
                    "",
                ),
                (
                    "a\n\t猫|z\nx",
                    "i<Down><PgDn>X<Esc>gg.",
                    "a\n|X\t猫z\nxX",
                    N,
                    "",
                ),
                (
                    "|a\n猫b\nc",
                    "2GA<End><Down><Down>X<Esc>gg.",
                    "a\n猫b|X\ncX",
                    N,
                    "",
                ),
                (
                    "|猫a\n\tbc",
                    "i<Down><Home>X<Esc>ggl.",
                    "猫a\nX|X\tbc",
                    N,
                    "",
                ),
                ("|a\nb", "2i<Up><Enter>X<Esc>", "\nX\n|Xa\nb", N, ""),
            ],
        );
    }

    #[test]
    fn dot_keeps_insert_moves_that_only_change_the_wanted_column() {
        table(
            true,
            &[
                (
                    "|abcde\n\nABCDE",
                    "3li<Down><Home><Down>X<Esc>u.",
                    "abcde\n\n|XABCDE",
                    N,
                    "",
                ),
                (
                    "|abcd\nx\nABCDE",
                    "2li<Down><End><Down>X<Esc>u.",
                    "abcd\nx\nABCDE|X",
                    N,
                    "",
                ),
            ],
        );
    }

    #[test]
    fn insert_repeat_records_only_effective_keys() {
        table(
            true,
            &[
                ("|abcde", "i<BS>X<Esc>3l.", "Xab|Xcde", N, ""),
                ("|abc", "2i<BS>X<Esc>", "X|Xabc", N, ""),
                ("|abc", "2i<BS>X<Esc>u", "|abc", N, ""),
                ("|a\n", "Gi<Del>X<Esc>gg.", "|Xa\nX", N, ""),
                ("|abcdef", "i<Right><Del>X<Esc>3l.", "aXcde|X", N, ""),
                ("|abcdef", "i<Right><Del>X<Esc>3l.u", "aXcd|ef", N, ""),
            ],
        );
    }

    #[test]
    fn dot_replaces_logical_jump_and_page_counts() {
        table(
            true,
            &[
                ("|a\nb\nc\nd", "dGu2.", "|c\nd", N, "=a\nb"),
                ("a\nb\nc\n|d", "dggu2.", "|a", N, "=b\nc\nd"),
                ("a\nb\n|c\nd", "d1Gu1.", "|d", N, "=a\nb\nc"),
            ],
        );
        let source = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj";
        for (command, replay, count, remaining) in [
            ("d<PgDn>", "2.", "2", "h\ni\nj"),
            ("d2<PgDn>", ".", "2", "h\ni\nj"),
            ("d2<PgDn>", "1.", "1", "e\nf\ng\nh\ni\nj"),
        ] {
            let mut e = Editor::new(source, true);
            keys(&mut e, command, 1);
            keys(&mut e, "u", 1);
            keys(&mut e, replay, 3);
            let mut direct = Editor::new(source, true);
            keys(&mut direct, &format!("d{count}<PgDn>"), 3);
            assert_eq!(e.buffer.text(), remaining);
            assert_eq!(
                (e.buffer, e.cursor, e.register.text),
                (direct.buffer, direct.cursor, direct.register.text)
            );
        }
    }

    #[test]
    fn visual_yank_resets_wanted_cell_and_empty_change_keeps_register() {
        table(
            true,
            &[
                ("|abcd\nwxyz", "v$jyj", "abcd\n|wxyz", N, "abcd\nwxyz"),
                ("|abc", "yyiZ<Esc>uc0<Esc>p", "abc\n|abc", N, "=abc"),
                ("|abc", "yyiZ<Esc>uc0<Esc><C-r>", "Z|abc", N, "=abc"),
                ("|abc", "yyiZ<Esc>uc0<Esc>l.", "a|Zbc", N, "=abc"),
            ],
        );
    }

    #[test]
    fn repeat_budget_counts_serialized_breaks() {
        let limit = noted_core::limits::MAX_DOC_BYTES as usize;
        let many = "9".repeat(40);
        for br in ["\n", "\r\n"] {
            for (yank, breaks) in [("2yy", 2), ("vjy", 1)] {
                let first = "x".repeat(limit / 2 - 1 - breaks);
                let source = format!("{first}{br}y{br}");
                let unit = first.len() + 1 + breaks * br.len();
                for put in ['p', 'P'] {
                    let mut e = Editor::new(&source, true);
                    keys(&mut e, &format!("{yank}{many}{put}"), 1);
                    assert_eq!(e.buffer.len() - source.len(), unit * (limit / unit));
                    keys(&mut e, "u", 1);
                    assert_eq!(e.buffer.text(), source);
                }
            }
            // Both the break made by `o` and the typed Enter belong to each copy.
            let source = format!("a{br}b");
            let mut e = Editor::new(&source, true);
            let word = "Ω".repeat(510);
            keys(&mut e, &format!("{many}o{word}<Enter>x<Esc>"), 1);
            let unit = word.len() + 1 + 2 * br.len();
            assert_eq!(e.buffer.len() - source.len(), unit * (limit / unit));
        }
        // Crossing the limit by an ordinary paste or typing is still editable and undoable.
        let mut e = Editor::new("a\r\n", true);
        let large = "x".repeat(limit + 1);
        assert_eq!(e.paste(&large), Outcome::Changed);
        keys(&mut e, "iZ<Esc>", 1);
        assert_eq!(e.buffer.len(), 3 + large.len() + 1);
        keys(&mut e, "2u", 1);
        assert_eq!(e.buffer.text(), "a\r\n");
    }

    #[test]
    fn nonmodal_aliases_reach_their_destinations() {
        for (start, aliases, end) in [
            ("a|bc", &["<C-a>", "<C-A-b>", "<Home>"][..], "|abc"),
            ("a|bc", &["<C-e>", "<C-A-f>", "<End>"][..], "abc|"),
            ("a|bc", &["<C-b>", "<Left>"][..], "|abc"),
            ("a|bc", &["<C-f>", "<Right>"][..], "ab|c"),
            ("ab\n中|文", &["<C-p>", "<Up>"][..], "ab|\n中文"),
            ("a|b\n12", &["<C-n>", "<Down>"][..], "ab\n1|2"),
            ("|a—b ++", &["<C-Right>", "<A-f>"][..], "a—b |++"),
            ("abc\n|  xyz", &["<C-Left>", "<A-b>"][..], "abc|\n  xyz"),
            (
                "λ|b\n\n中文\nz",
                &["<A-n>", "<C-Down>", "<A-]>"][..],
                "λb\n\n中|文\nz",
            ),
            (
                "ab\n\n中|文",
                &["<A-p>", "<C-Up>", "<A-[>"][..],
                "a|b\n\n中文",
            ),
            ("ab\n中|文", &["<A-lt>", "<C-A-p>"][..], "a|b\n中文"),
            ("a|b\n中文", &["<A-gt>", "<C-A-n>"][..], "ab\n中|文"),
        ] {
            for keys in aliases {
                table(false, &[(start, keys, end, I, "")]);
            }
        }
        table(
            false,
            &[
                ("a\n|bc", "<C-w>", "a|bc", I, "\n"),
                ("abc|\ndef", "<A-d>", "abc|def", I, "\n"),
                ("|one two", "<S-A-F><C-x>", "|two", I, "one "),
            ],
        );
    }

    #[test]
    fn insert_paste_and_delete_runs_have_separate_undo_groups() {
        table(
            true,
            &[
                ("|a", "i1<paste>23<Esc>u", "1λ\n\0\nX|a", N, ""),
                ("|a", "i1<paste>23<Esc>2u", "1|a", N, ""),
            ],
        );
        table(
            false,
            &[
                ("|abc", "<Del><Del><C-u>", "|abc", I, "b"),
                ("|abc", "<Del><C-d><C-u>", "|bc", I, "b"),
                ("|a", "12<Enter>x<C-u><C-u>", "12|a", I, ""),
            ],
        );
    }

    #[test]
    fn command_status_outcomes_and_cancel() {
        let mut e = Editor::new("abc", true);
        keys(&mut e, "2d", 1);
        assert_eq!(e.status(), "NORMAL 2d");
        keys(&mut e, "<Esc>:wq", 1);
        assert_eq!(e.command_line(), Some(":wq"));
        keys(&mut e, "<Esc>", 1);
        assert_eq!(e.command_line(), None);
        for (s, c) in [
            (":w", Command::Save),
            (":q", Command::Quit),
            (":q!", Command::ForceQuit),
            (":x", Command::SaveQuit),
            (":wq", Command::SaveQuit),
        ] {
            keys(&mut e, s, 1);
            assert_eq!(keys(&mut e, "<Enter>", 1), Outcome::Command(c));
        }
        assert_eq!(
            keys(&mut e, ":why<Enter>", 1),
            Outcome::Message("not an editor command: why".into())
        );
        keys(&mut e, "/ab", 1);
        assert_eq!(e.command_line(), Some("/ab"));
        keys(&mut e, "<Esc>", 1);
        for (vim, setup, status) in [
            (true, "", "NORMAL"),
            (true, "V", "V-LINE"),
            (true, "v", "VISUAL"),
            (true, "i", "INSERT"),
            (false, "", ""),
        ] {
            let mut e = Editor::new("", vim);
            keys(&mut e, setup, 1);
            assert_eq!(e.status(), status);
            for (s, c) in [
                ("<C-s>", Command::Save),
                ("<C-o>", Command::Draft),
                ("<F2>", Command::Preview),
            ] {
                assert_eq!(keys(&mut e, s, 1), Outcome::Command(c));
            }
            if !vim {
                assert_eq!(keys(&mut e, "<Esc>", 1), Outcome::Command(Command::Leave));
            }
        }
    }
    #[test]
    fn counted_line_edits_once_and_undo_once() {
        let text = "a\r\n".repeat(1200);
        let mut e = Editor::new(&text, true);
        keys(&mut e, "1000dd", 1);
        assert_eq!(e.buffer.revision(), 1);
        assert_eq!(e.buffer.text(), "a\r\n".repeat(200));
        keys(&mut e, "u", 1);
        assert_eq!(e.buffer.text(), text);
        assert!(!e.history.can_undo());
        let rev = e.buffer.revision();
        keys(&mut e, "G3p", 1);
        assert_eq!(e.buffer.revision(), rev + 1);
        assert_eq!(e.buffer.line_count(), 4201);
    }
    #[test]
    fn blocked_vertical_keeps_redo_and_register() {
        let mut e = Editor::new("a\nb", true);
        keys(&mut e, "xudk", 1);
        let rev = e.buffer.revision();
        keys(&mut e, "dkGdj", 1);
        assert_eq!(e.buffer.revision(), rev);
        assert_eq!(e.register.text, "a");
        assert!(!e.register.linewise);
        assert!(!e.history.can_undo());
        assert!(e.history.can_redo());
    }
    #[test]
    fn dot_after_history_eviction() {
        let mut e = Editor::new("first next", true);
        e.history = History::with_limits(1, 1);
        keys(&mut e, "ciw文字<Esc>", 1);
        assert!(!e.history.can_undo());
        keys(&mut e, "w.", 1);
        assert_eq!(e.buffer.text(), "文字 文字");
    }
    #[test]
    fn sticky_display_cells_and_line_ends() {
        table(
            true,
            &[
                (
                    "\t中e\u{301}|z\nx\n1234567890",
                    "jj",
                    "\t中e\u{301}z\nx\n1234567|890",
                    N,
                    "",
                ),
                ("|a\nlong\nx\nlonger", "$jjj", "a\nlong\nx\nlonge|r", N, ""),
            ],
        );
    }
}
