//! Vim command parsing and repeatable changes. A target is resolved at the cursor on each replay.
use super::*;
use motion::{TextObject, object};
use std::mem;

#[derive(Clone, Debug, Default)]
pub(super) struct Grammar {
    pending: Pending,
    pub(super) prompt: Option<String>,
    pub(super) search: Option<String>,
    last: Option<Recipe>,
    inserting: Option<(Recipe, u64)>,
}
#[derive(Clone, Debug, Default)]
struct Pending {
    before: usize,
    after: usize,
    op: Option<char>,
    prefix: Option<char>,
}
impl Pending {
    fn count(&self) -> usize {
        self.before.max(1).saturating_mul(self.after.max(1))
    }
    fn digit(&mut self, c: char) -> bool {
        let n = if self.op.is_some() {
            &mut self.after
        } else {
            &mut self.before
        };
        if !c.is_ascii_digit() || (*n == 0 && c == '0') {
            return false;
        }
        *n = n
            .saturating_mul(10)
            .saturating_add(c as usize - '0' as usize);
        true
    }
}
impl Grammar {
    pub(super) fn status(&self, mode: &str) -> String {
        let p = &self.pending;
        let mut keys = String::new();
        if p.before > 0 {
            keys.push_str(&p.before.to_string());
        }
        keys.extend(p.op);
        if p.after > 0 {
            keys.push_str(&p.after.to_string());
        }
        keys.extend(p.prefix);
        if keys.is_empty() {
            mode.to_owned()
        } else {
            format!("{mode} {keys}")
        }
    }
    pub(super) fn clear_pending(&mut self) {
        self.pending = Pending::default();
    }
    pub(super) fn append_prompt(&mut self, text: &str) -> bool {
        if let Some(s) = self.prompt.as_mut() {
            s.push_str(text);
            true
        } else {
            false
        }
    }
}
#[derive(Clone, Debug)]
enum Target {
    Lines,
    Motion(Motion),
    Page(Motion),
    Search(Motion, String),
    Object(TextObject),
    Visual(Shape),
}
#[derive(Clone, Copy, Debug)]
enum Shape {
    Lines(usize),
    Chars(usize),
    Multi { rows: usize, end_chars: usize },
}
#[derive(Clone, Debug)]
enum Change {
    Operate(char, Target),
    Insert(char),
    Put { before: bool, register: Register },
    Paste(String),
}
#[derive(Clone, Debug)]
enum Input {
    Text(String),
    Key(KeyEvent),
}
#[derive(Clone, Debug)]
struct Recipe {
    change: Change,
    count: usize,
    insert: Vec<Input>,
}
impl Recipe {
    fn new(change: Change, count: usize) -> Self {
        Self {
            change,
            count,
            insert: Vec::new(),
        }
    }
}
impl Editor {
    pub(super) fn modal_key(&mut self, key: KeyEvent, page: usize) -> Outcome {
        if self.modal.prompt.is_some() {
            return self.prompt_key(key, page);
        }
        if self.mode == Mode::Insert {
            if key.code == KeyCode::Esc {
                self.finish_insert(page);
            } else {
                self.vim_insert_key(key, page);
            }
            return Outcome::None;
        }
        let c = plain_char(key);
        let mut p = mem::take(&mut self.modal.pending);
        let count = p.count();
        let visual = self.anchor.is_some();
        if let Some(prefix) = p.prefix {
            if prefix == 'g' && c == Some('g') {
                let m = if p.before != 0 || p.after != 0 {
                    Motion::Line(count)
                } else {
                    Motion::FirstLine
                };
                self.address(p, Target::Motion(m), page);
            } else if let Some(obj) = text_object(prefix, c) {
                self.address(p, Target::Object(obj), page);
            }
            return Outcome::None;
        }
        if c.is_some_and(|c| p.digit(c)) {
            self.modal.pending = p;
            return Outcome::None;
        }
        if c == Some('g') || (p.op.is_some() && matches!(c, Some('i' | 'a'))) {
            p.prefix = c;
            self.modal.pending = p;
            return Outcome::None;
        }
        if c == Some('/') || (c == Some(':') && !visual && p.op.is_none()) {
            self.modal.prompt = c.map(|c| c.to_string());
            self.modal.pending = p;
            return Outcome::None;
        }
        if let Some(m) = normal_motion(key) {
            let target = match m {
                _ if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) => Target::Page(m),
                Motion::LastLine if p.before != 0 || p.after != 0 => {
                    Target::Motion(Motion::Line(count))
                }
                Motion::SearchNext | Motion::SearchPrev => {
                    Target::Search(m, self.modal.search.clone().unwrap_or_default())
                }
                _ => Target::Motion(m),
            };
            self.address(p, target, page);
            return Outcome::None;
        }
        if let Some(op) = p.op {
            if c == Some(op) {
                self.address(p, Target::Lines, page);
            }
            return Outcome::None;
        }
        if visual {
            match c {
                Some('v' | 'V') => self.toggle_visual(c == Some('V')),
                Some(op @ ('d' | 'x' | 'y' | 'c')) => {
                    if let Some(r) = self.selection() {
                        let shape = self.shape(r);
                        self.execute_range(
                            Recipe::new(
                                Change::Operate(
                                    if op == 'x' { 'd' } else { op },
                                    Target::Visual(shape),
                                ),
                                1,
                            ),
                            r,
                        );
                    }
                }
                _ if key.code == KeyCode::Esc => {
                    self.mode = Mode::Normal;
                    self.anchor = None;
                }
                _ => {}
            }
            return Outcome::None;
        }
        let change = match c {
            Some(op @ ('d' | 'y' | 'c')) => {
                p.op = Some(op);
                self.modal.pending = p;
                None
            }
            Some('x') => Some(Change::Operate('d', Target::Motion(Motion::Right))),
            Some('D' | 'C') => Some(Change::Operate(
                if c == Some('D') { 'd' } else { 'c' },
                Target::Motion(Motion::LineEnd),
            )),
            Some(cmd @ ('i' | 'I' | 'a' | 'A' | 'o' | 'O')) => Some(Change::Insert(cmd)),
            Some('p' | 'P') => Some(Change::Put {
                before: c == Some('P'),
                register: self.register.clone(),
            }),
            Some('u') => {
                self.restore(false, count);
                None
            }
            _ if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('r') => {
                self.restore(true, count);
                None
            }
            Some('v' | 'V') => {
                self.toggle_visual(c == Some('V'));
                if count > 1 {
                    self.travel(
                        if c == Some('V') {
                            Motion::Down
                        } else {
                            Motion::Right
                        },
                        count - 1,
                    );
                }
                None
            }
            Some('.') => {
                if let Some(mut recipe) = self.modal.last.clone() {
                    if p.before != 0 {
                        recipe.count = count;
                        if let Change::Operate(
                            _,
                            Target::Motion(
                                m @ (Motion::FirstLine | Motion::LastLine | Motion::Line(_)),
                            ),
                        ) = &mut recipe.change
                        {
                            *m = Motion::Line(count);
                        }
                    }
                    self.replay(recipe, page);
                }
                None
            }
            _ => None,
        };
        if let Some(change) = change {
            self.execute(Recipe::new(change, count), page);
        }
        Outcome::None
    }

    fn vim_insert_key(&mut self, key: KeyEvent, page: usize) {
        let mut utf8 = [0; 4];
        let inserted: Option<&str> = match (key.modifiers, key.code) {
            (KeyModifiers::NONE, KeyCode::Tab) => {
                Some(&"    "[..4 - display_col(&self.buffer, self.cursor) % 4])
            }
            (KeyModifiers::NONE, KeyCode::Enter) => Some("\n"),
            _ => plain_char(key).map(|c| &*c.encode_utf8(&mut utf8)),
        };
        if let Some(text) = inserted {
            self.replace(chars(self.cursor, self.cursor), text);
            if let Some((recipe, _)) = &mut self.modal.inserting {
                if let Some(Input::Text(s)) = recipe.insert.last_mut() {
                    s.push_str(text);
                } else {
                    recipe.insert.push(Input::Text(text.to_owned()));
                }
            }
        } else {
            let (cursor, wanted, revision) = (self.cursor, self.wanted, self.buffer.revision());
            self.insert_key(key, page);
            if (self.cursor != cursor
                || self.buffer.revision() != revision
                || !self.same_wanted_cell(wanted))
                && let Some((recipe, _)) = &mut self.modal.inserting
            {
                recipe.insert.push(Input::Key(key));
            }
        }
    }

    // At a stationary cursor, an implicit goal and that cursor's display cell are equivalent.
    fn same_wanted_cell(&self, before: Option<usize>) -> bool {
        match (before, self.wanted) {
            (Some(cell), None) | (None, Some(cell)) => {
                cell == display_col(&self.buffer, self.cursor)
            }
            _ => before == self.wanted,
        }
    }
    fn prompt_key(&mut self, key: KeyEvent, page: usize) -> Outcome {
        let Some(s) = self.modal.prompt.as_mut() else {
            return Outcome::None;
        };
        match key.code {
            KeyCode::Esc => {
                self.modal.prompt = None;
                self.modal.clear_pending();
            }
            KeyCode::Backspace => {
                if s.len() > 1 {
                    s.pop();
                }
            }
            KeyCode::Enter => {
                let line = self.modal.prompt.take().unwrap_or_default();
                let p = mem::take(&mut self.modal.pending);
                if let Some(search) = line.strip_prefix('/') {
                    self.modal.search = Some(search.to_owned());
                    self.address(
                        p,
                        Target::Search(Motion::SearchNext, search.to_owned()),
                        page,
                    );
                } else {
                    return match line.as_str() {
                        ":w" => Outcome::Command(Command::Save),
                        ":q" => Outcome::Command(Command::Quit),
                        ":wq" | ":x" => Outcome::Command(Command::SaveQuit),
                        ":q!" => Outcome::Command(Command::ForceQuit),
                        _ => Outcome::Message(format!("not an editor command: {}", &line[1..])),
                    };
                }
            }
            _ => {
                if let Some(c) = plain_char(key) {
                    s.push(c);
                }
            }
        }
        Outcome::None
    }
    fn toggle_visual(&mut self, linewise: bool) {
        let mode = if linewise {
            Mode::VisualLine
        } else {
            Mode::Visual
        };
        if self.mode == mode {
            self.mode = Mode::Normal;
            self.anchor = None;
        } else {
            self.anchor.get_or_insert(self.cursor);
            self.mode = mode;
        }
    }
    fn address(&mut self, p: Pending, t: Target, page: usize) {
        let count = p.count();
        if let Some(op) = p.op {
            self.execute(Recipe::new(Change::Operate(op, t), count), page);
        } else if let Target::Page(m) = t {
            self.travel(m, count.saturating_mul(page));
        } else if let Target::Search(m, _) | Target::Motion(m) = t {
            self.travel(m, count);
        }
    }
    fn shape(&self, r: Range) -> Shape {
        if let Some((a, b)) = r.lines {
            Shape::Lines(b - a + 1)
        } else if r.from.line == r.to.line {
            Shape::Chars(
                self.buffer.line(r.from.line)[r.from.col..r.to.col]
                    .chars()
                    .count(),
            )
        } else {
            Shape::Multi {
                rows: r.to.line - r.from.line,
                end_chars: self.buffer.line(r.to.line)[..r.to.col].chars().count(),
            }
        }
    }
    fn resolve(&self, op: char, t: &Target, n: usize, page: usize) -> Option<Range> {
        let b = &self.buffer;
        let at = self.cursor;
        Some(match *t {
            Target::Lines => self.lines(at.line, at.line.saturating_add(n - 1)),
            Target::Visual(Shape::Lines(rows)) => {
                self.lines(at.line, at.line.saturating_add(n.saturating_mul(rows) - 1))
            }
            Target::Visual(Shape::Chars(0)) => chars(at, at),
            Target::Visual(Shape::Chars(width)) => chars(
                at,
                motion(b, at, Motion::Right, n.saturating_mul(width), None),
            ),
            Target::Visual(Shape::Multi { rows, end_chars }) => {
                let line = at.line.saturating_add(rows.saturating_mul(n));
                if line > b.end().line {
                    return Some(chars(at, b.end()));
                }
                let end = b
                    .line(line)
                    .char_indices()
                    .nth(end_chars)
                    .map_or(b.line(line).len(), |(i, _)| i);
                chars(at, pos(line, end))
            }
            Target::Object(obj) => self.counted_object(obj, n)?,
            Target::Search(m, ref s) => {
                let found = range(b, at, m, n, Some(s));
                if found.from == found.to && !found.linewise() {
                    return None;
                }
                found
            }
            Target::Motion(Motion::Up) | Target::Page(Motion::Up) if at.line == 0 => return None,
            Target::Motion(Motion::Down) | Target::Page(Motion::Down)
                if at.line == b.end().line =>
            {
                return None;
            }
            Target::Page(m) => range(b, at, m, n.saturating_mul(page), None),
            Target::Motion(Motion::WordNext)
                if op == 'c'
                    && b.line(at.line)[at.col..]
                        .chars()
                        .next()
                        .is_some_and(|c| !c.is_whitespace()) =>
            {
                let word = object(b, at, TextObject::InnerWord)?;
                if n == 1 {
                    chars(at, word.to)
                } else {
                    let end = motion(b, word.to, Motion::Left, 1, None);
                    chars(at, range(b, end, Motion::WordEnd, n - 1, None).to)
                }
            }
            Target::Motion(m) => range(b, at, m, n, None),
        })
    }
    fn counted_object(&self, obj: TextObject, count: usize) -> Option<Range> {
        let mut r = object(&self.buffer, self.cursor, obj)?;
        for _ in 1..count {
            let next = match obj {
                TextObject::InnerParagraph => {
                    let line = r.lines?.1 + 1;
                    if line == self.buffer.line_count() {
                        break;
                    }
                    object(&self.buffer, pos(line, 0), obj)
                }
                TextObject::InnerParen => self.outer_paren(r),
                // In Vim a counted inner quote includes the two quotes themselves.
                TextObject::InnerQuote(_) => {
                    return Some(chars(self.step(r.from, false), self.step(r.to, true)));
                }
                _ if r.to.col == self.buffer.line(r.to.line).len() && r.to < self.buffer.end() => {
                    let next = self.step(r.to, true);
                    if obj == TextObject::InnerWord
                        && !self.buffer.line(next.line).starts_with(char::is_whitespace)
                    {
                        Some(chars(r.to, next))
                    } else {
                        object(&self.buffer, next, obj)
                    }
                }
                _ => object(&self.buffer, r.to, obj),
            };
            let Some(next) = next else { break };
            r = if let (Some((first, _)), Some((_, last))) = (r.lines, next.lines) {
                self.lines(first, last)
            } else if next.to <= r.to {
                break;
            } else {
                chars(r.from.min(next.from), next.to)
            };
        }
        Some(r)
    }

    fn outer_paren(&self, inner: Range) -> Option<Range> {
        let mut open = self.step(inner.from, false);
        while open != Pos::default() {
            let before = self.step(open, false);
            let pair = object(&self.buffer, before, TextObject::InnerParen)?;
            if pair.to > inner.to {
                return Some(pair);
            }
            // The preceding character can be ')' of an adjacent sibling.
            open = self.step(pair.from, false);
        }
        None
    }
    fn execute(&mut self, recipe: Recipe, page: usize) {
        let rev = self.buffer.revision();
        match &recipe.change {
            Change::Operate(op, t) => {
                if let Some(r) = self.resolve(*op, t, recipe.count, page) {
                    self.execute_range(recipe, r);
                }
                return;
            }
            Change::Insert(cmd) => {
                self.history.begin(self.cursor);
                self.mode = Mode::Insert;
                self.open_insert(*cmd);
                self.modal.inserting = Some((recipe, rev));
                return;
            }
            Change::Put { before, register } => {
                self.history.begin(self.cursor);
                self.put(*before, register, recipe.count);
            }
            Change::Paste(text) => {
                let copies = repeat_count(self.serialized_len(text), recipe.count);
                if copies == 0 {
                    return;
                }
                self.history.begin(self.cursor);
                self.paste_after(&text.repeat(copies));
            }
        }
        self.history.end();
        if self.buffer.revision() != rev {
            self.modal.last = Some(recipe);
        }
    }
    fn execute_range(&mut self, recipe: Recipe, r: Range) {
        let Change::Operate(op, _) = recipe.change else {
            return;
        };
        if r.from == r.to && !r.linewise() && op != 'c' {
            self.anchor = None;
            self.mode = Mode::Normal;
            return;
        }
        let start = if let Some((first, _)) = r.lines {
            pos(first, 0)
        } else {
            r.from
        };
        if r.linewise() || r.from != r.to {
            self.register = Register {
                text: if let Some((first, last)) = r.lines {
                    self.buffer
                        .slice(pos(first, 0), pos(last, self.buffer.line(last).len()))
                } else {
                    self.buffer.slice(r.from, r.to)
                },
                linewise: r.linewise(),
            };
        }
        let visual = self.anchor.take().is_some();
        self.mode = Mode::Normal;
        if op == 'y' {
            if visual {
                self.cursor = normal_pos(&self.buffer, start);
                self.wanted = None;
            }
            return;
        }
        let rev = self.buffer.revision();
        self.history.begin(self.cursor);
        if op == 'c' {
            // Keep one empty logical line for the insertion, even at EOF.
            let bounds = if let Some((_, last)) = r.lines {
                chars(start, pos(last, self.buffer.line(last).len()))
            } else {
                r
            };
            self.replace(bounds, "");
            self.mode = Mode::Insert;
            self.modal.inserting = Some((recipe, rev));
        } else {
            self.replace(r, "");
            if r.linewise() {
                let line = start.line.min(self.buffer.end().line);
                self.cursor = motion(&self.buffer, pos(line, 0), Motion::FirstNonBlank, 1, None);
            }
            self.cursor = normal_pos(&self.buffer, self.cursor);
            self.history.end();
            if self.buffer.revision() != rev {
                self.modal.last = Some(recipe);
            }
        }
    }
    fn open_insert(&mut self, cmd: char) {
        self.wanted = None;
        self.cursor = match cmd {
            'a' => self.dest(Motion::Right),
            'A' | 'o' => self.dest(Motion::LineEnd),
            'I' => self.dest(Motion::FirstNonBlank),
            'O' => self.dest(Motion::LineStart),
            _ => self.cursor,
        };
        if matches!(cmd, 'o' | 'O') {
            let at = self.cursor;
            self.replace(chars(at, at), "\n");
            if cmd == 'O' {
                self.cursor = at;
            }
        }
    }
    fn put(&mut self, before: bool, reg: &Register, n: usize) {
        let mut bytes = self.serialized_len(&reg.text);
        if reg.linewise {
            bytes = bytes.saturating_add(self.break_bytes());
        }
        let copies = repeat_count(bytes, n);
        if copies == 0 {
            return;
        }
        if reg.linewise {
            let at = self.dest(if before {
                Motion::LineStart
            } else {
                Motion::LineEnd
            });
            let unit = if before {
                format!("{}\n", reg.text)
            } else {
                format!("\n{}", reg.text)
            };
            self.replace(chars(at, at), &unit.repeat(copies));
            self.cursor = motion(
                &self.buffer,
                pos(at.line + usize::from(!before), 0),
                Motion::FirstNonBlank,
                1,
                None,
            );
        } else if !reg.text.is_empty() {
            let at = if before {
                self.cursor
            } else {
                self.dest(Motion::Right)
            };
            self.replace(chars(at, at), &reg.text.repeat(copies));
            self.cursor = self.dest(Motion::Left);
        }
        self.cursor = normal_pos(&self.buffer, self.cursor);
    }
    fn break_bytes(&self) -> usize {
        1 + usize::from(self.crlf)
    }

    fn serialized_len(&self, text: &str) -> usize {
        if self.crlf {
            text.len()
                .saturating_add(text.bytes().filter(|&b| b == b'\n').count())
        } else {
            text.len()
        }
    }

    fn insert_bytes(&self, recipe: &Recipe) -> usize {
        let breaks = if matches!(recipe.change, Change::Insert('o' | 'O')) {
            self.break_bytes()
        } else {
            0
        };
        recipe
            .insert
            .iter()
            .fold(breaks, |bytes, input| match input {
                Input::Text(s) => bytes.saturating_add(self.serialized_len(s)),
                Input::Key(_) => bytes,
            })
    }
    fn play_input(&mut self, inputs: &[Input], page: usize) {
        for input in inputs {
            match input {
                Input::Text(s) => self.replace(chars(self.cursor, self.cursor), s),
                Input::Key(k) => self.insert_key(*k, page),
            }
        }
    }
    fn finish_insert(&mut self, page: usize) {
        if let Some((recipe, rev)) = self.modal.inserting.take() {
            if let Change::Insert(cmd) = recipe.change
                && recipe.count > 1
                && self.buffer.revision() != rev
            {
                self.repeat_insert(cmd, &recipe, page);
            }
            if self.buffer.revision() != rev {
                self.modal.last = Some(recipe);
            }
        }
        self.history.end();
        self.cursor = self.dest(Motion::Left);
        self.wanted = None;
        self.mode = Mode::Normal;
    }

    fn repeat_insert(&mut self, cmd: char, recipe: &Recipe, page: usize) {
        let open_line = matches!(cmd, 'o' | 'O');
        let extra = repeat_count(self.insert_bytes(recipe), recipe.count).saturating_sub(1);
        if extra == 0 {
            return;
        }
        let text = match recipe.insert.as_slice() {
            [] => Some(""),
            [Input::Text(s)] => Some(s.as_str()),
            _ => None,
        };
        if let Some(text) = text {
            let unit = if open_line {
                format!("\n{text}")
            } else {
                text.to_owned()
            };
            self.replace(chars(self.cursor, self.cursor), &unit.repeat(extra));
        } else {
            for _ in 0..extra {
                if open_line {
                    self.open_insert('o');
                }
                self.play_input(&recipe.insert, page);
            }
        }
    }
    fn replay(&mut self, mut recipe: Recipe, page: usize) {
        if repeat_count(self.insert_bytes(&recipe), 1) == 0 {
            return;
        }
        let inputs = mem::take(&mut recipe.insert);
        self.execute(recipe, page);
        if self.mode == Mode::Insert {
            self.play_input(&inputs, page);
            if let Some((recipe, _)) = &mut self.modal.inserting {
                recipe.insert = inputs;
            }
            self.finish_insert(page);
        }
    }
    pub(super) fn modal_paste(&mut self, text: &str) {
        self.modal.clear_pending();
        self.anchor = None;
        if self.mode == Mode::Insert {
            self.replace(chars(self.cursor, self.cursor), text);
            self.modal.last = Some(Recipe::new(Change::Paste(text.to_owned()), 1));
            self.modal.inserting =
                Some((Recipe::new(Change::Insert('i'), 1), self.buffer.revision()));
        } else {
            self.mode = Mode::Normal;
            self.paste_after(text);
            self.modal.last = Some(Recipe::new(Change::Paste(text.to_owned()), 1));
        }
    }
    fn paste_after(&mut self, text: &str) {
        let at = self.dest(Motion::Right);
        self.replace(chars(at, at), text);
        self.cursor = self.dest(Motion::Left);
    }
}
// A typed count may saturate usize. Bound text generated by a single repeat to a document.
fn repeat_count(bytes: usize, count: usize) -> usize {
    count.min(noted_core::limits::MAX_DOC_BYTES as usize / bytes.max(1))
}
fn text_object(prefix: char, c: Option<char>) -> Option<TextObject> {
    Some(match (prefix, c?) {
        ('i', 'w') => TextObject::InnerWord,
        ('a', 'w') => TextObject::AWord,
        ('i', q @ ('\'' | '"' | '`')) => TextObject::InnerQuote(q),
        ('i', '(' | ')' | 'b') => TextObject::InnerParen,
        ('i', 'p') => TextObject::InnerParagraph,
        _ => return None,
    })
}
fn normal_motion(key: KeyEvent) -> Option<Motion> {
    use Motion::*;
    let m = match plain_char(key) {
        Some('h') => Left,
        Some('j') => Down,
        Some('k') => Up,
        Some('l') => Right,
        Some('b') => WordBack,
        Some('w') => WordNext,
        Some('e') => WordEnd,
        Some('0') => LineStart,
        Some('^') => FirstNonBlank,
        Some('$') => LineEnd,
        Some('G') => LastLine,
        Some('n') => SearchNext,
        Some('N') => SearchPrev,
        _ if key.modifiers.is_empty() => match key.code {
            KeyCode::Up => Up,
            KeyCode::Down => Down,
            KeyCode::Left => Left,
            KeyCode::Right => Right,
            KeyCode::Home => LineStart,
            KeyCode::End => LineEnd,
            KeyCode::PageUp => Up,
            KeyCode::PageDown => Down,
            _ => return None,
        },
        _ => return None,
    };
    Some(m)
}
