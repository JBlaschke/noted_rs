//! The grouped undo history of the TUI editor (`docs/DESIGN.md` §5.6 and §9 "History").
//!
//! A group is what one `u` undoes: one vim command or one stay in Insert mode, or without vim a
//! run of typed characters or of deletions by one key. The editor decides where a group begins
//! and ends; this type keeps the replacements of the open group and applies them backwards or
//! forwards. Inside a group, neighbouring replacements that continue each other (typing on,
//! Delete after Delete, Backspace after Backspace) are held as one, so a long run costs one
//! step and its bytes.
//!
//! The history holds at most `limits::EDITOR_HISTORY_STEPS` groups and
//! `limits::EDITOR_HISTORY_BYTES` of removed and inserted text, undo and redo together, and
//! drops the oldest groups first. A group that alone is over the byte bound cannot be kept: its
//! steps are dropped as they come, so memory stays within the bound, and when it ends the whole
//! undo side is cleared, since the older groups cannot be undone across a change that is no
//! longer recorded.

use std::collections::VecDeque;

use noted_core::limits::{EDITOR_HISTORY_BYTES, EDITOR_HISTORY_STEPS};

use super::buffer::{Buffer, Pos};

#[cfg(test)]
thread_local! {
    // bytes that `reverse` has moved on this thread
    static REVERSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn reverse(text: &str) -> String {
    #[cfg(test)]
    REVERSED.with(|n| n.set(n.get() + text.len()));
    text.chars().rev().collect()
}

#[derive(Debug, Clone)]
struct Step {
    from: Pos,
    // the end of `inserted` when it was written at `from`
    end: Pos,
    removed: String,
    inserted: String,
    // The direction in which deletions have grown `removed`. A step grows one way only, so a
    // run that alternates Delete and Backspace is a row of steps and no text is moved twice.
    grow: Grow,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Grow {
    // `removed` is one piece so far
    Open,
    // Delete: pieces are appended
    Forward,
    // Backspace: `removed` is held with its characters in reverse order until the step is settled
    Backward,
}

impl Step {
    fn new(from: Pos, removed: &str, inserted: &str) -> Step {
        Step {
            from,
            end: from.advance(inserted),
            removed: removed.to_owned(),
            inserted: inserted.to_owned(),
            grow: Grow::Open,
        }
    }

    fn settle(&mut self) {
        if self.grow == Grow::Backward {
            self.removed = reverse(&self.removed);
            self.grow = Grow::Forward;
        }
    }

    /// Adds a replacement that continues this step; false when it does not.
    fn extend(&mut self, from: Pos, removed: &str, inserted: &str) -> bool {
        if removed.is_empty() && from == self.end {
            self.inserted.push_str(inserted);
            self.end = from.advance(inserted);
            return true;
        }
        if !inserted.is_empty() || !self.inserted.is_empty() {
            return false;
        }
        if from == self.from && self.grow != Grow::Backward {
            self.grow = Grow::Forward;
            self.removed.push_str(removed);
            return true;
        }
        if from.advance(removed) == self.from && self.grow != Grow::Forward {
            if self.grow == Grow::Open {
                self.removed = reverse(&self.removed);
                self.grow = Grow::Backward;
            }
            self.removed.extend(removed.chars().rev());
            self.from = from;
            self.end = from;
            return true;
        }
        false
    }
}

#[derive(Debug, Clone)]
struct Group {
    cursor: Pos,
    steps: Vec<Step>,
    bytes: usize,
}

impl Group {
    fn new(cursor: Pos) -> Group {
        Group {
            cursor,
            steps: Vec::new(),
            bytes: 0,
        }
    }

    fn push(&mut self, from: Pos, removed: &str, inserted: &str) {
        self.bytes += removed.len() + inserted.len();
        if let Some(last) = self.steps.last_mut() {
            if last.extend(from, removed, inserted) {
                return;
            }
            last.settle();
        }
        self.steps.push(Step::new(from, removed, inserted));
    }
}

#[derive(Debug, Clone)]
struct Open {
    group: Group,
    // over the byte bound on its own: nothing is kept
    lost: bool,
}

/// The undo and redo groups of one editor, bounded by `noted_core::limits::EDITOR_HISTORY_*`.
#[derive(Debug, Clone)]
pub struct History {
    undo: VecDeque<Group>,
    redo: Vec<Group>,
    open: Option<Open>,
    // bytes of the groups in `undo` and `redo`; the open group counts its own
    bytes: usize,
    max_steps: usize,
    max_bytes: usize,
}

impl Default for History {
    fn default() -> History {
        History {
            undo: VecDeque::new(),
            redo: Vec::new(),
            open: None,
            bytes: 0,
            max_steps: EDITOR_HISTORY_STEPS,
            max_bytes: EDITOR_HISTORY_BYTES,
        }
    }
}

impl History {
    /// A history with its own bounds, for tests; production code takes them from `noted_core`.
    #[cfg(test)]
    pub(crate) fn with_limits(max_steps: usize, max_bytes: usize) -> History {
        History {
            max_steps,
            max_bytes,
            ..History::default()
        }
    }

    /// Opens a group; `cursor` is where undo puts the cursor back. A group still open ends first.
    pub fn begin(&mut self, cursor: Pos) {
        self.end();
        self.open = Some(Open {
            group: Group::new(cursor),
            lost: false,
        });
    }

    /// Changes `buffer` as [`Buffer::replace`] does and records the change; returns what `replace`
    /// returns. The start is clamped and the range ordered first, so what is recorded is what was
    /// changed. Outside a group the change is a group of its own.
    pub fn edit(&mut self, buffer: &mut Buffer, from: Pos, to: Pos, text: &str) -> Pos {
        let (from, to) = (buffer.clamp(from), buffer.clamp(to));
        let (from, to) = if to < from { (to, from) } else { (from, to) };
        let removed = buffer.slice(from, to);
        let end = buffer.replace(from, to, text);
        self.record(from, &removed, text);
        end
    }

    /// Records, after the fact, that `removed` at `from` was replaced by `inserted`, both with LF
    /// between lines. `from` must be the ordered, clamped start of the change, as [`History::edit`]
    /// finds it; a wrong one cannot panic but makes the undo meaningless. Outside a group the
    /// change is a group of its own with `from` as its cursor. A change of no byte records nothing
    /// and keeps the redo side; any other drops it.
    pub fn record(&mut self, from: Pos, removed: &str, inserted: &str) {
        if removed == inserted {
            return;
        }
        let alone = self.open.is_none();
        if alone {
            self.begin(from);
        }
        self.drop_redo();
        let size = removed.len() + inserted.len();
        let max_bytes = self.max_bytes;
        let Some(open) = self.open.as_mut() else {
            return;
        };
        if !open.lost && open.group.bytes + size > max_bytes {
            open.lost = true;
            open.group = Group::new(open.group.cursor);
            self.undo.clear();
            self.bytes = 0;
        }
        if !open.lost {
            open.group.push(from, removed, inserted);
            self.trim();
        }
        if alone {
            self.end();
        }
    }

    /// Closes the open group; a group without changes is dropped.
    pub fn end(&mut self) {
        let Some(open) = self.open.take() else {
            return;
        };
        if open.lost || open.group.steps.is_empty() {
            return;
        }
        let mut group = open.group;
        if let Some(last) = group.steps.last_mut() {
            last.settle();
        }
        self.bytes += group.bytes;
        self.undo.push_back(group);
        self.trim();
    }

    /// Undoes the last group (closing the open one first) and returns the cursor from before it.
    pub fn undo(&mut self, buffer: &mut Buffer) -> Option<Pos> {
        self.end();
        let group = self.undo.pop_back()?;
        for step in group.steps.iter().rev() {
            buffer.replace(step.from, step.end, &step.removed);
        }
        let cursor = buffer.clamp(group.cursor);
        self.redo.push(group);
        Some(cursor)
    }

    /// Redoes the last undone group and returns the end of its last change; a mode that cannot
    /// rest there, such as vim's Normal at the end of a line, moves the cursor itself.
    pub fn redo(&mut self, buffer: &mut Buffer) -> Option<Pos> {
        self.end();
        let group = self.redo.pop()?;
        let mut cursor = group.cursor;
        for step in &group.steps {
            cursor = buffer.replace(step.from, step.from.advance(&step.removed), &step.inserted);
        }
        self.undo.push_back(group);
        Some(buffer.clamp(cursor))
    }

    /// True while a group is open, so the editor can go on with a run.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// True when [`History::undo`] has a group, the open one included.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
            || self
                .open
                .as_ref()
                .is_some_and(|o| !o.group.steps.is_empty())
    }

    /// True when [`History::redo`] has a group.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn drop_redo(&mut self) {
        let bytes: usize = self.redo.iter().map(|g| g.bytes).sum();
        self.bytes -= bytes;
        self.redo.clear();
    }

    // Drops the oldest undo groups while the groups or the bytes, the open group included, are over the bounds.
    fn trim(&mut self) {
        let open = self.open.as_ref().map_or((0, 0), |o| (1, o.group.bytes));
        while !self.undo.is_empty()
            && (self.undo.len() + self.redo.len() + open.0 > self.max_steps
                || self.bytes + open.1 > self.max_bytes)
        {
            if let Some(oldest) = self.undo.pop_front() {
                self.bytes -= oldest.bytes;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::buffer::test_support::{Rng, lines};
    use super::*;

    fn pos(line: usize, col: usize) -> Pos {
        Pos { line, col }
    }

    /// A buffer and its history, changed as the editor will change them.
    struct Rig {
        buf: Buffer,
        hist: History,
    }

    impl Rig {
        fn new(text: &str) -> Rig {
            Rig::with(text, History::default())
        }

        fn with(text: &str, hist: History) -> Rig {
            Rig {
                buf: Buffer::new(text),
                hist,
            }
        }

        fn edit(&mut self, from: Pos, to: Pos, text: &str) -> Pos {
            self.hist.edit(&mut self.buf, from, to, text)
        }

        fn text(&self) -> String {
            self.buf.text()
        }

        fn undo_all(&mut self) -> usize {
            let mut n = 0;
            while self.hist.undo(&mut self.buf).is_some() {
                n += 1;
            }
            n
        }

        fn redo_all(&mut self) -> usize {
            let mut n = 0;
            while self.hist.redo(&mut self.buf).is_some() {
                n += 1;
            }
            n
        }
    }

    #[test]
    fn a_group_is_undone_and_redone_as_one() {
        let mut r = Rig::new("one two three\nfour");
        r.hist.begin(pos(0, 4));
        r.edit(pos(0, 4), pos(0, 8), "");
        r.edit(pos(0, 4), pos(0, 4), "2");
        r.edit(pos(1, 0), pos(1, 4), "4");
        r.hist.end();
        assert_eq!(r.text(), "one 2three\n4");
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 4)));
        assert_eq!(r.text(), "one two three\nfour");
        assert_eq!(r.hist.undo(&mut r.buf), None);
        assert_eq!(r.hist.redo(&mut r.buf), Some(pos(1, 1)));
        assert_eq!(r.text(), "one 2three\n4");
        assert_eq!(r.hist.redo(&mut r.buf), None);
        assert!(r.hist.can_undo() && !r.hist.can_redo());
    }

    #[test]
    fn nothing_to_undo_or_redo_changes_nothing() {
        let mut r = Rig::new("abc");
        assert_eq!(r.hist.undo(&mut r.buf), None);
        assert_eq!(r.hist.redo(&mut r.buf), None);
        assert_eq!(r.buf.revision(), 0);
        assert!(!r.hist.can_undo() && !r.hist.can_redo() && !r.hist.is_open());
    }

    #[test]
    fn groups_are_undone_one_at_a_time_in_order() {
        let mut r = Rig::new("");
        for (i, word) in ["a", "b", "c"].into_iter().enumerate() {
            r.hist.begin(pos(0, i));
            r.edit(pos(0, i), pos(0, i), word);
            r.hist.end();
        }
        assert_eq!(r.text(), "abc");
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 2)));
        assert_eq!(r.text(), "ab");
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 1)));
        assert_eq!(r.hist.redo(&mut r.buf), Some(pos(0, 2)));
        assert_eq!(r.text(), "ab");
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 1)));
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 0)));
        assert_eq!(r.text(), "");
        assert_eq!(r.redo_all(), 3);
        assert_eq!(r.text(), "abc");
    }

    #[test]
    fn a_new_change_clears_redo() {
        let mut r = Rig::new("abc");
        r.edit(pos(0, 0), pos(0, 1), "");
        r.edit(pos(0, 0), pos(0, 1), "");
        r.hist.undo(&mut r.buf);
        assert!(r.hist.can_redo());
        // opening a group changes nothing
        r.hist.begin(pos(0, 0));
        assert!(r.hist.can_redo());
        r.hist.end();
        assert!(r.hist.can_redo());
        r.edit(pos(0, 0), pos(0, 0), "x");
        assert!(!r.hist.can_redo());
        assert_eq!(r.hist.redo(&mut r.buf), None);
        assert_eq!(r.text(), "xbc");
        assert_eq!(r.undo_all(), 2);
        assert_eq!(r.text(), "abc");
    }

    #[test]
    fn a_change_without_a_group_is_a_group_of_its_own() {
        let mut r = Rig::new("abc");
        r.edit(pos(0, 0), pos(0, 1), "");
        r.edit(pos(0, 0), pos(0, 1), "");
        assert!(!r.hist.is_open());
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 0)));
        assert_eq!(r.text(), "bc");
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 0)));
        assert_eq!(r.text(), "abc");
    }

    #[test]
    fn an_empty_group_is_dropped_and_a_change_of_nothing_is_not_recorded() {
        let mut r = Rig::new("abc");
        r.hist.begin(pos(0, 0));
        r.hist.record(pos(0, 1), "", "");
        r.hist.end();
        assert!(!r.hist.can_undo());
        r.hist.end();
        r.hist.begin(pos(0, 0));
        r.hist.begin(pos(0, 1));
        r.edit(pos(0, 1), pos(0, 2), "");
        assert!(r.hist.can_undo());
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 1)));
        assert_eq!(r.undo_all(), 0);
    }

    #[test]
    fn undo_closes_an_open_group_first() {
        let mut r = Rig::new("abc");
        r.hist.begin(pos(0, 3));
        r.edit(pos(0, 3), pos(0, 3), "d");
        assert!(r.hist.is_open());
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 3)));
        assert!(!r.hist.is_open());
        assert_eq!(r.text(), "abc");
    }

    #[test]
    fn a_typed_run_is_one_step_and_one_undo() {
        let mut r = Rig::new("ab\ncd");
        r.hist.begin(pos(0, 1));
        let mut at = pos(0, 1);
        for c in "xyz é\n🙂ok".chars() {
            at = r.edit(at, at, &c.to_string());
        }
        r.hist.end();
        assert_eq!(r.text(), "axyz é\n🙂okb\ncd");
        assert_eq!(r.hist.undo.back().map(|g| g.steps.len()), Some(1));
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 1)));
        assert_eq!(r.text(), "ab\ncd");
        assert_eq!(r.hist.redo(&mut r.buf), Some(pos(1, 6)));
        assert_eq!(r.text(), "axyz é\n🙂okb\ncd");
    }

    #[test]
    fn a_run_of_backspaces_and_a_run_of_deletes_are_one_step_each() {
        let mut r = Rig::new("hello wörld\nnext");
        // Backspace from the end of "hello": the cursor moves left with each
        r.hist.begin(pos(0, 5));
        for col in (0..5).rev() {
            r.edit(pos(0, col), pos(0, col + 1), "");
        }
        r.hist.end();
        assert_eq!(r.text(), " wörld\nnext");
        // Delete forward over "wö", then the line break
        r.hist.begin(pos(0, 1));
        r.edit(pos(0, 1), pos(0, 2), "");
        r.edit(pos(0, 1), pos(0, 3), "");
        r.edit(pos(0, 1), pos(0, 2), "");
        r.edit(pos(0, 1), pos(0, 2), "");
        r.edit(pos(0, 1), pos(0, 2), "");
        r.edit(pos(0, 1), pos(1, 0), "");
        r.hist.end();
        assert_eq!(r.text(), " next");
        assert!(r.hist.undo.iter().all(|g| g.steps.len() == 1));
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 1)));
        assert_eq!(r.text(), " wörld\nnext");
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 5)));
        assert_eq!(r.text(), "hello wörld\nnext");
        assert_eq!(r.redo_all(), 2);
        assert_eq!(r.text(), " next");
    }

    #[test]
    fn backspaces_over_a_line_break_and_multibyte_text_restore_exactly() {
        let mut r = Rig::new("ab\r\ncé🙂");
        let mut at = r.buf.end();
        r.hist.begin(at);
        while at != pos(0, 0) {
            let from = if at.col == 0 {
                pos(at.line - 1, r.buf.line(at.line - 1).len())
            } else {
                let line = r.buf.line(at.line);
                pos(
                    at.line,
                    (0..at.col)
                        .rev()
                        .find(|&i| line.is_char_boundary(i))
                        .unwrap_or(0),
                )
            };
            r.edit(from, at, "");
            at = from;
        }
        r.hist.end();
        assert_eq!(r.text(), "");
        assert_eq!(r.hist.undo.back().map(|g| g.steps.len()), Some(1));
        r.hist.undo(&mut r.buf);
        assert_eq!(r.text(), "ab\r\ncé🙂");
        r.hist.redo(&mut r.buf);
        assert_eq!(r.text(), "");
    }

    #[test]
    fn typing_after_a_deletion_at_the_same_place_replaces_it() {
        let mut r = Rig::new("one two");
        r.hist.begin(pos(0, 0));
        r.edit(pos(0, 0), pos(0, 3), "");
        for (i, c) in ["1", "2"].into_iter().enumerate() {
            r.edit(pos(0, i), pos(0, i), c);
        }
        r.hist.end();
        assert_eq!(r.text(), "12 two");
        assert_eq!(r.hist.undo.back().map(|g| g.steps.len()), Some(1));
        r.hist.undo(&mut r.buf);
        assert_eq!(r.text(), "one two");
        r.hist.redo(&mut r.buf);
        assert_eq!(r.text(), "12 two");
    }

    #[test]
    fn changes_that_do_not_continue_each_other_stay_separate_steps() {
        let mut r = Rig::new("abcdef");
        r.hist.begin(pos(0, 0));
        r.edit(pos(0, 0), pos(0, 0), "x");
        r.edit(pos(0, 4), pos(0, 4), "y");
        r.edit(pos(0, 0), pos(0, 1), "");
        r.edit(pos(0, 5), pos(0, 6), "");
        r.hist.end();
        assert_eq!(r.text(), "abcydf");
        assert_eq!(r.hist.undo.back().map(|g| g.steps.len()), Some(4));
        r.hist.undo(&mut r.buf);
        assert_eq!(r.text(), "abcdef");
        r.hist.redo(&mut r.buf);
        assert_eq!(r.text(), "abcydf");
    }

    /// The grouping of §9 without vim, as the editor will drive the history. The rule itself (a
    /// movement ends a run, Enter, cut, put and paste are groups of their own) belongs to the
    /// `Editor` of WP-108c, whose tests repeat these rows with real keys; this driver only shows
    /// that `begin`, `edit` and `end` can carry it.
    #[derive(Clone, Copy, PartialEq)]
    enum Run {
        Typing,
        Backspace,
        Delete,
    }

    enum Key {
        Char(char),
        Backspace,
        Delete,
        Enter,
        Move(Pos),
        Cut(Pos, Pos),
        Paste(&'static str),
        // a typed character over a selection: two groups, the removal and the typing
        TypeOverSelection(Pos, Pos, char),
    }

    struct Typist {
        rig: Rig,
        cursor: Pos,
        run: Option<Run>,
    }

    impl Typist {
        fn new(text: &str) -> Typist {
            Typist {
                rig: Rig::new(text),
                cursor: pos(0, 0),
                run: None,
            }
        }

        fn start_run(&mut self, run: Run) {
            if self.run != Some(run) {
                self.rig.hist.end();
                self.rig.hist.begin(self.cursor);
                self.run = Some(run);
            }
        }

        fn own_group(&mut self) {
            self.rig.hist.end();
            self.run = None;
            self.rig.hist.begin(self.cursor);
        }

        fn press(&mut self, key: Key) {
            let at = self.cursor;
            match key {
                Key::Char(c) => {
                    self.start_run(Run::Typing);
                    self.cursor = self.rig.edit(at, at, &c.to_string());
                }
                Key::Backspace => {
                    self.start_run(Run::Backspace);
                    let from = pos(at.line, at.col.saturating_sub(1));
                    self.rig.edit(from, at, "");
                    self.cursor = from;
                }
                Key::Delete => {
                    self.start_run(Run::Delete);
                    self.rig.edit(at, pos(at.line, at.col + 1), "");
                }
                Key::Enter => {
                    self.own_group();
                    self.cursor = self.rig.edit(at, at, "\n");
                    self.rig.hist.end();
                }
                Key::Move(to) => {
                    self.rig.hist.end();
                    self.run = None;
                    self.cursor = to;
                }
                Key::Cut(from, to) => {
                    self.own_group();
                    self.rig.edit(from, to, "");
                    self.cursor = from;
                    self.rig.hist.end();
                }
                Key::Paste(text) => {
                    self.own_group();
                    self.cursor = self.rig.edit(at, at, text);
                    self.rig.hist.end();
                }
                Key::TypeOverSelection(from, to, c) => {
                    self.own_group();
                    self.rig.edit(from, to, "");
                    self.rig.hist.end();
                    self.cursor = from;
                    self.run = None;
                    self.press(Key::Char(c));
                }
            }
        }

        fn groups(&mut self) -> usize {
            self.rig.hist.end();
            self.rig.hist.undo.len()
        }
    }

    #[test]
    fn without_vim_a_typed_run_is_one_group_and_a_movement_ends_it() {
        let mut t = Typist::new("");
        for c in "hello".chars() {
            t.press(Key::Char(c));
        }
        t.press(Key::Move(pos(0, 2)));
        t.press(Key::Char('X'));
        t.press(Key::Char('Y'));
        assert_eq!(t.groups(), 2);
        assert_eq!(t.rig.text(), "heXYllo");
        t.rig.hist.undo(&mut t.rig.buf);
        assert_eq!(t.rig.text(), "hello");
        t.rig.hist.undo(&mut t.rig.buf);
        assert_eq!(t.rig.text(), "");
    }

    #[test]
    fn a_movement_sent_while_the_run_is_open_is_the_group_boundary() {
        let mut t = Typist::new("");
        t.press(Key::Char('a'));
        t.press(Key::Char('b'));
        assert!(t.rig.hist.is_open());
        assert!(t.rig.hist.undo.is_empty());
        t.press(Key::Move(pos(0, 2)));
        assert!(!t.rig.hist.is_open());
        assert_eq!(t.rig.hist.undo.len(), 1);
        t.press(Key::Char('c'));
        t.press(Key::Char('d'));
        assert!(t.rig.hist.is_open());
        assert_eq!(t.rig.text(), "abcd");
        assert_eq!(t.rig.hist.undo(&mut t.rig.buf), Some(pos(0, 2)));
        assert_eq!(t.rig.text(), "ab");
        assert_eq!(t.rig.hist.undo(&mut t.rig.buf), Some(pos(0, 0)));
        assert_eq!(t.rig.text(), "");
        assert_eq!(t.rig.hist.undo(&mut t.rig.buf), None);
    }

    #[test]
    fn without_vim_a_deletion_run_is_one_group_per_key() {
        let mut t = Typist::new("abcdefgh");
        t.press(Key::Move(pos(0, 4)));
        t.press(Key::Backspace);
        t.press(Key::Backspace);
        t.press(Key::Delete);
        t.press(Key::Delete);
        t.press(Key::Backspace);
        assert_eq!(t.rig.text(), "agh");
        // Backspace run, Delete run, Backspace run
        assert_eq!(t.groups(), 3);
        t.rig.hist.undo(&mut t.rig.buf);
        assert_eq!(t.rig.text(), "abgh");
        t.rig.hist.undo(&mut t.rig.buf);
        assert_eq!(t.rig.text(), "abefgh");
        t.rig.hist.undo(&mut t.rig.buf);
        assert_eq!(t.rig.text(), "abcdefgh");
    }

    #[test]
    fn without_vim_other_edits_are_groups_of_their_own() {
        let mut t = Typist::new("one two three");
        t.press(Key::Char('a'));
        t.press(Key::Enter);
        t.press(Key::Char('b'));
        t.press(Key::Enter);
        t.press(Key::Enter);
        t.press(Key::Paste("p\nq"));
        t.press(Key::Paste("r"));
        t.press(Key::Cut(pos(0, 0), pos(0, 1)));
        // a, Enter, b, Enter, Enter, paste, paste, cut
        assert_eq!(t.groups(), 8);
        t.rig.undo_all();
        assert_eq!(t.rig.text(), "one two three");
    }

    #[test]
    fn replacing_a_selection_by_a_typed_character_is_two_groups() {
        let mut t = Typist::new("one two three");
        t.press(Key::TypeOverSelection(pos(0, 4), pos(0, 7), 'X'));
        assert_eq!(t.rig.text(), "one X three");
        // the typing goes on in its own run
        t.press(Key::Char('Y'));
        assert_eq!(t.rig.text(), "one XY three");
        assert_eq!(t.groups(), 2);
        t.rig.hist.undo(&mut t.rig.buf);
        assert_eq!(t.rig.text(), "one  three");
        t.rig.hist.undo(&mut t.rig.buf);
        assert_eq!(t.rig.text(), "one two three");
        assert_eq!(t.rig.redo_all(), 2);
        assert_eq!(t.rig.text(), "one XY three");
    }

    #[test]
    fn one_vim_command_and_one_insert_session_are_one_group_each() {
        // `3x` is one command of three deletions; `cw` is the removal and the typing of one stay in Insert
        let mut r = Rig::new("alpha beta gamma");
        r.hist.begin(pos(0, 0));
        for _ in 0..3 {
            r.edit(pos(0, 0), pos(0, 1), "");
        }
        r.hist.end();
        r.hist.begin(pos(0, 0));
        r.edit(pos(0, 0), pos(0, 2), "");
        for (i, c) in "OK".chars().enumerate() {
            r.edit(pos(0, i), pos(0, i), &c.to_string());
        }
        r.hist.end();
        assert_eq!(r.text(), "OK beta gamma");
        assert_eq!(r.hist.undo.len(), 2);
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 0)));
        assert_eq!(r.text(), "ha beta gamma");
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 0)));
        assert_eq!(r.text(), "alpha beta gamma");
    }

    #[test]
    fn the_default_bounds_are_the_limits_of_core() {
        let h = History::default();
        assert_eq!(h.max_steps, noted_core::limits::EDITOR_HISTORY_STEPS);
        assert_eq!(h.max_bytes, noted_core::limits::EDITOR_HISTORY_BYTES);
        assert_eq!(h.max_steps, 1000);
        assert_eq!(h.max_bytes, 4 * 1024 * 1024);
    }

    #[test]
    fn the_oldest_groups_go_first_when_there_are_too_many() {
        let mut r = Rig::with("", History::with_limits(3, usize::MAX));
        for i in 0..5 {
            r.hist.begin(pos(0, i));
            r.edit(pos(0, i), pos(0, i), "x");
            r.hist.end();
        }
        assert_eq!(r.hist.undo.len(), 3);
        assert_eq!(r.undo_all(), 3);
        // the first two changes cannot be undone any more
        assert_eq!(r.text(), "xx");
        assert_eq!(r.redo_all(), 3);
        assert_eq!(r.text(), "xxxxx");
        // after undo the groups on the redo side count too
        r.hist.undo(&mut r.buf);
        r.edit(pos(0, 0), pos(0, 0), "y");
        assert_eq!(r.hist.undo.len() + r.hist.redo.len(), 3);
    }

    #[test]
    fn the_real_step_bound_is_a_thousand_groups() {
        let mut r = Rig::new("");
        for i in 0..1001 {
            r.hist.begin(pos(0, i));
            r.edit(pos(0, i), pos(0, i), "x");
            r.hist.end();
        }
        assert_eq!(r.undo_all(), 1000);
        assert_eq!(r.text(), "x");
    }

    #[test]
    fn the_oldest_groups_go_first_when_there_are_too_many_bytes() {
        // groups of 4 bytes with room for 10: two stay
        let mut r = Rig::with("", History::with_limits(usize::MAX, 10));
        for i in 0..4 {
            r.hist.begin(pos(0, i * 4));
            r.edit(pos(0, i * 4), pos(0, i * 4), "abcd");
            r.hist.end();
        }
        assert_eq!(r.hist.undo.len(), 2);
        assert_eq!(r.hist.bytes, 8);
        assert_eq!(r.undo_all(), 2);
        assert_eq!(r.text(), "abcdabcd");
        // removed text counts as well: 6 + 4 bytes fit, a third group does not
        let mut r = Rig::with("123456\nrest", History::with_limits(usize::MAX, 10));
        r.edit(pos(0, 0), pos(1, 0), "");
        r.edit(pos(0, 0), pos(0, 0), "abcd");
        assert_eq!(r.hist.bytes, 4);
        assert_eq!(r.hist.undo.len(), 1);
    }

    #[test]
    fn bytes_are_counted_over_the_open_group_too() {
        let mut r = Rig::with("", History::with_limits(usize::MAX, 10));
        r.edit(pos(0, 0), pos(0, 0), "abcd");
        r.edit(pos(0, 4), pos(0, 4), "efgh");
        assert_eq!(r.hist.undo.len(), 2);
        r.hist.begin(pos(0, 8));
        r.edit(pos(0, 8), pos(0, 8), "ij");
        r.edit(pos(0, 10), pos(0, 10), "kl");
        // the open group holds 4 bytes: only one older group of 4 fits beside it
        assert_eq!(r.hist.undo.len(), 1);
        assert!(r.hist.bytes + 4 <= 10);
        r.hist.end();
        assert_eq!(r.undo_all(), 2);
        assert_eq!(r.text(), "abcd");
    }

    #[test]
    fn a_redo_side_is_counted_and_released() {
        let mut r = Rig::with("", History::with_limits(usize::MAX, 8));
        r.edit(pos(0, 0), pos(0, 0), "abcd");
        r.edit(pos(0, 4), pos(0, 4), "efgh");
        r.hist.undo(&mut r.buf);
        assert_eq!(r.hist.bytes, 8);
        r.edit(pos(0, 4), pos(0, 4), "ij");
        // the undone group is gone; "abcd" and "ij" remain
        assert!(!r.hist.can_redo());
        assert_eq!(r.hist.bytes, 6);
        assert_eq!(r.undo_all(), 2);
        assert_eq!(r.text(), "");
    }

    #[test]
    fn a_group_over_the_byte_bound_is_not_kept_and_holds_no_memory() {
        let mut r = Rig::with("", History::with_limits(100, 32));
        r.edit(pos(0, 0), pos(0, 0), "keep");
        assert!(r.hist.can_undo());
        r.hist.begin(pos(0, 4));
        let mut at = pos(0, 4);
        let piece = "0123456789";
        for _ in 0..10_000 {
            at = r.edit(at, at, piece);
            // however long the group runs, the history stays within the bound
            let open = r.hist.open.as_ref().map_or(0, |o| o.group.bytes);
            assert!(r.hist.bytes + open <= 32);
        }
        assert!(
            r.hist
                .open
                .as_ref()
                .is_some_and(|o| o.lost && o.group.steps.is_empty())
        );
        r.hist.end();
        assert_eq!(r.text().len(), 4 + 100_000);
        // the older group cannot be undone across the lost change: nothing is left
        assert!(!r.hist.can_undo());
        assert_eq!(r.hist.bytes, 0);
        assert_eq!(r.hist.undo(&mut r.buf), None);
        assert_eq!(r.text().len(), 4 + 100_000);
        // a later change is recorded as usual
        r.edit(pos(0, 0), pos(0, 0), "z");
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 0)));
        assert_eq!(r.text().len(), 4 + 100_000);
    }

    #[test]
    fn one_change_over_the_byte_bound_is_not_copied() {
        let mut r = Rig::with("", History::with_limits(100, 16));
        r.edit(pos(0, 0), pos(0, 0), &"x".repeat(1000));
        assert!(!r.hist.can_undo());
        assert_eq!(r.hist.bytes, 0);
        r.edit(pos(0, 0), pos(0, 1000), "");
        assert!(!r.hist.can_undo());
        assert_eq!(r.text(), "");
    }

    #[test]
    fn a_group_exactly_at_the_byte_bound_is_kept() {
        let mut r = Rig::with("", History::with_limits(100, 16));
        r.edit(pos(0, 0), pos(0, 0), &"x".repeat(16));
        assert_eq!(r.hist.undo(&mut r.buf), Some(pos(0, 0)));
        assert_eq!(r.text(), "");
    }

    #[test]
    fn a_group_of_a_lost_run_over_the_real_bound_does_not_panic() {
        let mut r = Rig::new("");
        let big = "y".repeat(2 * 1024 * 1024);
        r.hist.begin(pos(0, 0));
        r.edit(pos(0, 0), pos(0, 0), &big);
        r.edit(pos(0, big.len()), pos(0, big.len()), &big);
        r.edit(pos(0, 0), pos(0, 0), "z");
        r.hist.end();
        assert!(!r.hist.can_undo());
        assert_eq!(r.text().len(), 4 * 1024 * 1024 + 1);
    }

    #[test]
    fn undo_and_redo_restore_the_exact_bytes_across_line_break_kinds() {
        let starts = [
            "",
            "one",
            "a\nb\nc\n",
            "a\r\nb\r\nc\r\n",
            "a\r\nb\r\nc",
            "a\r\nb\nc\r\n",
            "\r\n\r\n",
            "\n\n",
            "x\0y\rz\r\n\0",
            "\r",
            "é🙂\r\n\t\r\n",
        ];
        let mut rng = Rng(2024);
        for start in starts {
            for _ in 0..20 {
                let mut r = Rig::new(start);
                let mut states = vec![r.text()];
                let groups = 1 + rng.below(12);
                for _ in 0..groups {
                    let kept = r.hist.undo.len();
                    r.hist.begin(rng.pos(&r.buf));
                    for _ in 0..1 + rng.below(4) {
                        let (a, b) = (rng.pos(&r.buf), rng.pos(&r.buf));
                        let text = rng.text(5);
                        let from = a.min(b);
                        r.edit(from, a.max(b), &text);
                    }
                    r.hist.end();
                    // a group whose changes are all empty is dropped
                    if r.hist.undo.len() > kept {
                        states.push(r.text());
                    }
                }
                let last = r.buf.clone();
                // step back through every state
                for want in states.iter().rev().skip(1) {
                    assert!(r.hist.undo(&mut r.buf).is_some(), "{start:?}");
                    assert_eq!(&r.text(), want, "start {start:?}");
                }
                assert_eq!(r.hist.undo(&mut r.buf), None);
                assert_eq!(r.buf, Buffer::new(start));
                // and forward again
                for want in states.iter().skip(1) {
                    assert!(r.hist.redo(&mut r.buf).is_some());
                    assert_eq!(&r.text(), want, "start {start:?}");
                }
                assert_eq!(r.hist.redo(&mut r.buf), None);
                assert_eq!(r.buf, last);
                assert_eq!(lines(&r.buf), lines(&last));
            }
        }
    }

    #[test]
    fn first_changed_after_undo_and_redo() {
        let mut r = Rig::new("l0\nl1\nl2\nl3");
        r.hist.begin(pos(0, 0));
        r.edit(pos(2, 0), pos(2, 0), "x");
        r.hist.end();
        let rev = r.buf.revision();
        assert_eq!(rev, 1);
        r.hist.undo(&mut r.buf);
        assert_eq!(r.buf.revision(), 2);
        assert_eq!(r.buf.first_changed(rev), Some(2));
        assert_eq!(r.buf.first_changed(0), Some(2));
        r.hist.redo(&mut r.buf);
        assert_eq!(r.buf.revision(), 3);
        assert_eq!(r.buf.first_changed(2), Some(2));
        // a group of two changes
        r.hist.begin(pos(0, 0));
        r.edit(pos(3, 0), pos(3, 0), "y");
        r.edit(pos(1, 0), pos(1, 0), "z");
        r.hist.end();
        let rev = r.buf.revision();
        r.hist.undo(&mut r.buf);
        assert_eq!(r.buf.first_changed(rev), Some(1));
    }

    #[test]
    fn a_reversed_range_is_recorded_as_it_was_changed() {
        let mut b = Buffer::new("abc");
        let mut h = History::default();
        h.edit(&mut b, pos(0, 2), pos(0, 1), "X");
        assert_eq!(b.text(), "aXc");
        h.undo(&mut b);
        assert_eq!(b.text(), "abc");
        h.redo(&mut b);
        assert_eq!(b.text(), "aXc");
        // across lines
        let mut b = Buffer::new("ab\ncd");
        let mut h = History::default();
        h.edit(&mut b, pos(1, 1), pos(0, 1), "");
        assert_eq!(b.text(), "ad");
        h.undo(&mut b);
        assert_eq!(b.text(), "ab\ncd");
    }

    #[test]
    fn a_start_inside_a_character_is_clamped_before_it_is_recorded() {
        let mut b = Buffer::new("aé");
        let mut h = History::default();
        h.edit(&mut b, pos(0, 2), pos(0, 2), "X");
        assert_eq!(b.text(), "aXé");
        h.undo(&mut b);
        assert_eq!(b.text(), "aé");
        h.redo(&mut b);
        assert_eq!(b.text(), "aXé");
        // a place far outside, and the end of a text with a final break
        let mut b = Buffer::new("a\n");
        let mut h = History::default();
        h.edit(&mut b, pos(9, 9), pos(0, 0), "");
        assert_eq!(b.text(), "");
        h.undo(&mut b);
        assert_eq!(b.text(), "a\n");
    }

    #[test]
    fn edit_returns_what_replace_returns_and_is_a_group_of_its_own_outside_one() {
        let mut b = Buffer::new("ab");
        let mut h = History::default();
        assert_eq!(h.edit(&mut b, pos(0, 1), pos(0, 1), "x\ny"), pos(1, 1));
        assert!(!h.is_open());
        assert_eq!(h.undo(&mut b), Some(pos(0, 1)));
        assert_eq!(b.text(), "ab");
    }

    #[test]
    fn a_change_of_no_byte_is_not_recorded_and_keeps_redo() {
        let mut r = Rig::new("abc");
        r.edit(pos(0, 0), pos(0, 0), "X");
        r.hist.undo(&mut r.buf);
        assert!(r.hist.can_redo());
        let rev = r.buf.revision();
        r.edit(pos(0, 1), pos(0, 2), "b");
        r.hist.begin(pos(0, 0));
        r.edit(pos(0, 0), pos(0, 3), "abc");
        r.hist.end();
        r.hist.record(pos(0, 0), "q", "q");
        assert_eq!(r.buf.revision(), rev);
        assert!(r.hist.can_redo() && !r.hist.can_undo());
        assert_eq!(r.hist.redo(&mut r.buf), Some(pos(0, 1)));
        assert_eq!(r.text(), "Xabc");
    }

    #[test]
    fn alternating_delete_and_backspace_stays_linear_and_exact() {
        let n = 10_000;
        REVERSED.with(|c| c.set(0));
        let text = "abcdefghij".repeat(n / 10 * 2);
        let mut r = Rig::new(&text);
        let mid = text.len() / 2;
        r.hist.begin(pos(0, mid));
        let mut left = mid;
        for i in 0..n {
            if i % 2 == 0 {
                r.edit(pos(0, left), pos(0, left + 1), "");
            } else {
                left -= 1;
                r.edit(pos(0, left), pos(0, left + 1), "");
            }
        }
        // every byte is reversed at most twice: when its step turns, and when it is settled
        assert!(
            REVERSED.with(|n| n.get()) <= 2 * n,
            "{} bytes moved",
            REVERSED.with(|n| n.get())
        );
        let open = r.hist.open.as_ref().map(|o| o.group.steps.len());
        assert!(
            open.is_some_and(|steps| steps <= n / 2 + 1),
            "{open:?} steps"
        );
        r.hist.end();
        assert_eq!(r.buf.len(), text.len() - n);
        assert_eq!(r.hist.undo.back().map(|g| g.bytes), Some(n));
        r.hist.undo(&mut r.buf);
        assert_eq!(r.text(), text);
        r.hist.redo(&mut r.buf);
        assert_eq!(r.buf.len(), text.len() - n);
        r.hist.undo(&mut r.buf);
        assert_eq!(r.text(), text);
    }

    #[test]
    fn a_run_in_one_direction_is_one_step_and_a_turn_starts_another() {
        let mut r = Rig::new("0123456789é");
        r.hist.begin(pos(0, 5));
        r.edit(pos(0, 5), pos(0, 6), "");
        r.edit(pos(0, 5), pos(0, 6), "");
        r.edit(pos(0, 5), pos(0, 6), "");
        r.edit(pos(0, 4), pos(0, 5), "");
        r.edit(pos(0, 3), pos(0, 4), "");
        r.edit(pos(0, 2), pos(0, 3), "");
        r.hist.end();
        assert_eq!(r.text(), "0189é");
        assert_eq!(r.hist.undo.back().map(|g| g.steps.len()), Some(2));
        r.hist.undo(&mut r.buf);
        assert_eq!(r.text(), "0123456789é");
        r.hist.redo(&mut r.buf);
        assert_eq!(r.text(), "0189é");
    }

    #[test]
    fn the_last_break_is_undone_and_redone_to_the_exact_bytes() {
        for text in ["a\n", "a\nb\n", "\n", "a\r\nb\r\n", "x\n\n"] {
            let mut r = Rig::new(text);
            // delete the final break
            let end = r.buf.end();
            let before_break = pos(end.line - 1, r.buf.line(end.line - 1).len());
            r.edit(before_break, end, "");
            let without = r.text();
            assert_eq!(
                without.len(),
                text.len() - if text.contains("\r\n") { 2 } else { 1 }
            );
            // delete everything
            let end = r.buf.end();
            r.edit(pos(0, 0), end, "");
            assert_eq!(r.text(), "");
            // type at the end of the terminated text again
            r.hist.undo(&mut r.buf);
            r.hist.undo(&mut r.buf);
            assert_eq!(r.text(), text);
            let end = r.buf.end();
            r.edit(end, end, "z");
            assert!(r.text().starts_with(text) && r.text().ends_with('z'));
            r.hist.undo(&mut r.buf);
            assert_eq!(r.text(), text);
            assert!(r.hist.redo(&mut r.buf).is_some());
            r.hist.undo(&mut r.buf);
            assert_eq!(r.undo_all(), 0);
            assert_eq!(r.redo_all(), 1);
            assert!(r.text().ends_with('z'), "{text:?}");
        }
    }

    #[test]
    fn a_wild_place_is_recorded_without_a_panic() {
        let mut r = Rig::new("abc");
        r.hist.record(pos(usize::MAX, usize::MAX), "", "x");
        r.hist.record(pos(usize::MAX, usize::MAX), "y\nz", "");
        r.hist.begin(pos(usize::MAX, 0));
        r.hist.record(pos(7, usize::MAX), "q", "r");
        r.hist.end();
        r.undo_all();
        r.redo_all();
        assert_eq!(r.buf.len(), r.text().len());
    }

    /// Prints the time of 1,000 single-character edits and their undo on a 1 MiB text of 20,000 lines.
    #[test]
    #[ignore = "timing probe: prints the time, asserts none; run with --nocapture"]
    fn timing_of_a_large_text() {
        use std::time::Instant;
        // 20,000 lines of 51 or 52 bytes and a break each: exactly 1 MiB
        let base = "0123456789 abcdefghij klmnopqrst uvwxyz é";
        let pad = ".".repeat(51 - base.len());
        let extra = (1 << 20) - 20_000 * 52;
        let text: String = (0..20_000)
            .map(|i| format!("{base}{pad}{}\n", if i < extra { "x" } else { "" }))
            .collect();
        assert_eq!(text.len(), 1 << 20);
        let started = Instant::now();
        let mut r = Rig::new(&text);
        let loaded = started.elapsed();
        assert_eq!(r.text(), text);
        let lines = r.buf.line_count();
        let mut rng = Rng(1);
        let started = Instant::now();
        for i in 0..1000 {
            let at = pos(rng.below(lines), 3);
            r.hist.begin(at);
            if i % 50 == 0 {
                r.edit(at, at, "\n");
            } else {
                r.edit(at, at, "x");
            }
            r.hist.end();
        }
        let edited = started.elapsed();
        let first = r.buf.first_changed(0);
        let started = Instant::now();
        let undone = r.undo_all();
        let undo = started.elapsed();
        let started = Instant::now();
        let redone = r.redo_all();
        let redo = started.elapsed();
        r.undo_all();
        assert_eq!((undone, redone), (1000, 1000));
        assert_eq!(r.text(), text);
        println!(
            "{} bytes, {lines} lines: load {loaded:?}, 1000 edits {edited:?}, undo {undo:?}, redo {redo:?}, first_changed(0) {first:?}",
            text.len()
        );
    }
}
