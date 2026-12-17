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
    Key(KeyEvent, usize),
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
            return self.prompt_key(key);
        }
        if self.mode == Mode::Insert {
            if key.code == KeyCode::Esc {
                self.finish_insert();
            } else {
                if let Some((recipe, _)) = &mut self.modal.inserting {
                    if let Some(c) = plain_char(key) {
                        if let Some(Input::Text(s)) = recipe.insert.last_mut() {
                            s.push(c);
                        } else {
                            recipe.insert.push(Input::Text(c.to_string()));
                        }
                    } else {
                        recipe.insert.push(Input::Key(key, page));
                    }
                }
                self.insert_key(key, page);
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
                self.address(p, Target::Motion(m));
            } else if let Some(obj) = text_object(prefix, c) {
                self.address(p, Target::Object(obj));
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
        if let Some((m, mult)) = normal_motion(key, page) {
            let target = match m {
                Motion::LastLine if p.before != 0 || p.after != 0 => {
                    Target::Motion(Motion::Line(count))
                }
                Motion::SearchNext | Motion::SearchPrev => {
                    Target::Search(m, self.modal.search.clone().unwrap_or_default())
                }
                _ => Target::Motion(m),
            };
            if mult != 1 {
                p.before = count.saturating_mul(mult);
                p.after = 0;
            }
            self.address(p, target);
            return Outcome::None;
        }
        if let Some(op) = p.op {
            if c == Some(op) {
                self.address(p, Target::Lines);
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
                    }
                    self.replay(recipe);
                }
                None
            }
            _ => None,
        };
        if let Some(change) = change {
            self.execute(Recipe::new(change, count));
        }
        Outcome::None
    }
    fn prompt_key(&mut self, key: KeyEvent) -> Outcome {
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
                    self.address(p, Target::Search(Motion::SearchNext, search.to_owned()));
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
    fn address(&mut self, p: Pending, t: Target) {
        let count = p.count();
        if let Some(op) = p.op {
            self.execute(Recipe::new(Change::Operate(op, t), count));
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
    fn resolve(&self, op: char, t: &Target, n: usize) -> Option<Range> {
        let b = &self.buffer;
        let at = self.cursor;
        Some(match *t {
            Target::Lines => self.lines(at.line, at.line.saturating_add(n - 1)),
            Target::Visual(Shape::Lines(rows)) => {
                self.lines(at.line, at.line.saturating_add(n.saturating_mul(rows) - 1))
            }
            Target::Visual(Shape::Chars(width)) => chars(
                at,
                motion(b, at, Motion::Right, n.saturating_mul(width), None),
            ),
            Target::Visual(Shape::Multi { rows, end_chars }) => {
                let line = at
                    .line
                    .saturating_add(rows.saturating_mul(n))
                    .min(b.end().line);
                let end = b
                    .line(line)
                    .char_indices()
                    .nth(end_chars)
                    .map_or(b.line(line).len(), |(i, _)| i);
                chars(at, pos(line, end))
            }
            Target::Object(obj) => self.counted_object(obj, n)?,
            Target::Search(m, ref s) => {
                if motion(b, at, m, n, Some(s)) == at {
                    return None;
                }
                range(b, at, m, n, Some(s))
            }
            Target::Motion(Motion::Up) if at.line == 0 => return None,
            Target::Motion(Motion::Down) if at.line == b.end().line => return None,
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
            Target::Motion(Motion::Line(_)) => range(b, at, Motion::Line(n), 1, None),
            Target::Motion(m) => range(b, at, m, n, None),
        })
    }
    fn counted_object(&self, obj: TextObject, count: usize) -> Option<Range> {
        let mut r = object(&self.buffer, self.cursor, obj)?;
        for _ in 1..count {
            let at = match obj {
                TextObject::InnerParagraph => pos(r.lines?.1 + 1, 0),
                TextObject::InnerParen => {
                    let open = self.step(r.from, false);
                    if open.col == 0 && open.line == 0 {
                        break;
                    }
                    self.step(open, false)
                }
                TextObject::InnerQuote(_) => self.step(r.to, true),
                _ => r.to,
            };
            if at > self.buffer.end() {
                break;
            }
            let Some(next) = object(&self.buffer, at, obj) else {
                break;
            };
            if next.to <= r.to {
                break;
            }
            r = if let (Some((first, _)), Some((_, last))) = (r.lines, next.lines) {
                self.lines(first, last)
            } else {
                chars(r.from.min(next.from), next.to)
            };
        }
        Some(r)
    }
    fn execute(&mut self, recipe: Recipe) {
        let rev = self.buffer.revision();
        match &recipe.change {
            Change::Operate(op, t) => {
                if let Some(r) = self.resolve(*op, t, recipe.count) {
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
                self.history.begin(self.cursor);
                let at = self.dest(Motion::Right);
                let text = repeated(text, recipe.count);
                self.replace(chars(at, at), &text);
                self.cursor = self.dest(Motion::Left);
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
            return;
        }
        let start = if let Some((first, _)) = r.lines {
            pos(first, 0)
        } else {
            r.from
        };
        self.register = Register {
            text: if let Some((first, last)) = r.lines {
                self.buffer
                    .slice(pos(first, 0), pos(last, self.buffer.line(last).len()))
            } else {
                self.buffer.slice(r.from, r.to)
            },
            linewise: r.linewise(),
        };
        let visual = self.anchor.take().is_some();
        self.mode = Mode::Normal;
        if op == 'y' {
            if visual {
                self.cursor = normal_pos(&self.buffer, start);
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
            self.replace(chars(at, at), &repeated(&unit, n));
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
            self.replace(chars(at, at), &repeated(&reg.text, n));
            self.cursor = self.dest(Motion::Left);
        }
        self.cursor = normal_pos(&self.buffer, self.cursor);
    }
    fn play_input(&mut self, inputs: &[Input]) {
        for input in inputs {
            match input {
                Input::Text(s) => self.replace(chars(self.cursor, self.cursor), s),
                Input::Key(k, page) => self.insert_key(*k, *page),
            }
        }
    }
    fn finish_insert(&mut self) {
        if let Some((recipe, rev)) = self.modal.inserting.take() {
            if let Change::Insert(cmd) = recipe.change
                && recipe.count > 1
                && self.buffer.revision() != rev
            {
                let bytes = recipe
                    .insert
                    .iter()
                    .map(|i| match i {
                        Input::Text(s) => s.len(),
                        Input::Key(_, _) => 1,
                    })
                    .sum::<usize>()
                    .max(1);
                for _ in 1..repeat_count(bytes, recipe.count) {
                    if matches!(cmd, 'O' | 'o') {
                        self.open_insert('o');
                    }
                    self.play_input(&recipe.insert);
                }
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
    fn replay(&mut self, mut recipe: Recipe) {
        let inputs = mem::take(&mut recipe.insert);
        self.execute(recipe);
        if self.mode == Mode::Insert {
            self.play_input(&inputs);
            if let Some((recipe, _)) = &mut self.modal.inserting {
                recipe.insert = inputs;
            }
            self.finish_insert();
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
            self.execute(Recipe::new(Change::Paste(text.to_owned()), 1));
        }
    }
}
// A typed count may saturate usize. Bound text generated by a single repeat to a document.
fn repeat_count(bytes: usize, count: usize) -> usize {
    count.min((noted_core::limits::MAX_DOC_BYTES as usize / bytes.max(1)).max(1))
}
fn repeated(text: &str, count: usize) -> String {
    text.repeat(repeat_count(text.len(), count))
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
fn normal_motion(key: KeyEvent, page: usize) -> Option<(Motion, usize)> {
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
            KeyCode::PageUp => return Some((Up, page)),
            KeyCode::PageDown => return Some((Down, page)),
            _ => return None,
        },
        _ => return None,
    };
    Some((m, 1))
}
