//! The line buffer of the TUI editor (`docs/DESIGN.md` §5.6 and §9 "Editor").
//!
//! The buffer is the text split at its line break: LF, or CR LF when there is at least one LF
//! and every LF follows a CR (then the CRs are not part of the lines; otherwise a CR stays in
//! its line as a character). `line_count()` is the number of breaks plus one and `text()` is the
//! lines joined by the break, so a text that ends with a break ends with an empty line, `""` is
//! one empty line, and every break, the last one included, lies between two lines that an
//! ordinary range can span. The break is decided at load and kept for the session; whether a
//! text is unsaved is decided by comparing `text()` with the loaded bytes, not buffers.
//!
//! No call panics. A [`Pos`] that is out of range or inside a character is clamped by
//! [`Buffer::clamp`]: a line past the last one becomes the end of the last line, a column past
//! the end of its line becomes the end of the line, and a column inside a character moves back
//! to the start of that character.

use std::borrow::Cow;

/// A place in the text: a line and a byte offset in it, which is at a char boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Pos {
    /// Line index, from 0.
    pub line: usize,
    /// Byte offset in the line, from 0.
    pub col: usize,
}

impl Pos {
    /// The place after `text` (lines separated by LF) has been written at `self`.
    pub fn advance(self, text: &str) -> Pos {
        match text.rfind('\n') {
            None => Pos {
                line: self.line,
                col: self.col.saturating_add(text.len()),
            },
            Some(last) => Pos {
                line: self
                    .line
                    .saturating_add(text.bytes().filter(|&b| b == b'\n').count()),
                col: text.len() - last - 1,
            },
        }
    }
}

/// The text of the editor as lines, with the line break of the loaded text.
#[derive(Debug, Clone)]
pub struct Buffer {
    lines: Vec<String>,
    crlf: bool,
    bytes: usize,
    revision: u64,
    // (revision, first changed line); lines strictly increase and revisions increase, so the
    // first entry after a revision is the answer of `first_changed`
    changes: Vec<(u64, usize)>,
}

impl Default for Buffer {
    fn default() -> Buffer {
        Buffer::new("")
    }
}

impl PartialEq for Buffer {
    /// Equal when the lines and the line break are; the revision is not compared.
    fn eq(&self, other: &Buffer) -> bool {
        self.crlf == other.crlf && self.lines == other.lines
    }
}

impl Eq for Buffer {}

impl Buffer {
    /// Splits `text` by the line rule of §9; revision 0.
    pub fn new(text: &str) -> Buffer {
        let bytes = text.as_bytes();
        let mut crlf = false;
        for (i, &b) in bytes.iter().enumerate() {
            if b == b'\n' {
                crlf = i > 0 && bytes[i - 1] == b'\r';
                if !crlf {
                    break;
                }
            }
        }
        let mut lines = Vec::new();
        let mut pieces = text.split('\n').peekable();
        while let Some(piece) = pieces.next() {
            let piece = match crlf && pieces.peek().is_some() {
                true => piece.strip_suffix('\r').unwrap_or(piece),
                false => piece,
            };
            lines.push(piece.to_owned());
        }
        Buffer {
            lines,
            crlf,
            bytes: text.len(),
            revision: 0,
            changes: Vec::new(),
        }
    }

    /// The text with the buffer's own line break; `Buffer::new(t).text() == t` for every `t`.
    pub fn text(&self) -> String {
        let eol = self.eol();
        let mut out = String::with_capacity(self.bytes);
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push_str(eol);
            }
            out.push_str(line);
        }
        out
    }

    /// The number of lines: the number of line breaks plus one, so at least 1.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Line `n` without its break; empty when `n` is past the last line.
    pub fn line(&self, n: usize) -> &str {
        self.lines.get(n).map_or("", String::as_str)
    }

    /// The number of bytes of [`Buffer::text`].
    pub fn len(&self) -> usize {
        self.bytes
    }

    /// True when the text has no bytes.
    pub fn is_empty(&self) -> bool {
        self.bytes == 0
    }

    /// The end of the last line.
    pub fn end(&self) -> Pos {
        let line = self.lines.len() - 1;
        Pos {
            line,
            col: self.lines[line].len(),
        }
    }

    /// The nearest valid place at or before `pos`, as the module comment says.
    pub fn clamp(&self, pos: Pos) -> Pos {
        let Some(line) = self.lines.get(pos.line) else {
            return self.end();
        };
        let mut col = pos.col.min(line.len());
        while !line.is_char_boundary(col) {
            col -= 1;
        }
        Pos {
            line: pos.line,
            col,
        }
    }

    /// The text from `from` to `to` (both clamped; swapped when `to` is first), lines joined with LF.
    pub fn slice(&self, from: Pos, to: Pos) -> String {
        let (from, to) = self.ordered(from, to);
        if from.line == to.line {
            return self.lines[from.line][from.col..to.col].to_owned();
        }
        let mut out = String::new();
        out.push_str(&self.lines[from.line][from.col..]);
        for line in &self.lines[from.line + 1..to.line] {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(&self.lines[to.line][..to.col]);
        out
    }

    /// Replaces `from..to` (both clamped; swapped when `to` is first) by `text`, whose lines are
    /// separated by LF whatever the buffer's own break is, and returns the end of `text`.
    pub fn replace(&mut self, from: Pos, to: Pos, text: &str) -> Pos {
        let (from, to) = self.ordered(from, to);
        let end = from.advance(text);
        if from == to && text.is_empty() {
            return end;
        }
        if from.line == to.line && !text.contains('\n') {
            let line = &mut self.lines[from.line];
            if line[from.col..to.col] == *text {
                return end;
            }
            line.replace_range(from.col..to.col, text);
            self.bytes = self.bytes - (to.col - from.col) + text.len();
            self.revision += 1;
            self.note_change(from.line);
            return end;
        }
        let pieces: Vec<&str> = text.split('\n').collect();
        let head = &self.lines[from.line][..from.col];
        let tail = &self.lines[to.line][to.col..];
        let last = pieces.len() - 1;
        let mut new = Vec::with_capacity(pieces.len());
        for (i, piece) in pieces.iter().enumerate() {
            let mut size = piece.len();
            if i == 0 {
                size += head.len();
            }
            if i == last {
                size += tail.len();
            }
            let mut line = String::with_capacity(size);
            if i == 0 {
                line.push_str(head);
            }
            line.push_str(piece);
            if i == last {
                line.push_str(tail);
            }
            new.push(line);
        }
        let old = &self.lines[from.line..=to.line];
        let same = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        if same == old.len() && same == new.len() {
            return end;
        }
        let eol = self.eol().len();
        let old_bytes: usize = old.iter().map(String::len).sum::<usize>() + (old.len() - 1) * eol;
        let new_bytes: usize = new.iter().map(String::len).sum::<usize>() + (new.len() - 1) * eol;
        self.bytes = self.bytes - old_bytes + new_bytes;
        self.lines.splice(from.line..=to.line, new);
        self.revision += 1;
        self.note_change(from.line + same);
        end
    }

    /// The number of changes made since [`Buffer::new`]; one per [`Buffer::replace`] that changes a byte.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The first line that may differ from its state at revision `since`: every line before it
    /// has the same index and text as then. `None` when no line changed since. After removing
    /// lines at the end the answer may be `line_count()` or more.
    pub fn first_changed(&self, since: u64) -> Option<usize> {
        let at = self
            .changes
            .partition_point(|&(revision, _)| revision <= since);
        self.changes.get(at).map(|&(_, line)| line)
    }

    fn eol(&self) -> &'static str {
        if self.crlf { "\r\n" } else { "\n" }
    }

    fn ordered(&self, from: Pos, to: Pos) -> (Pos, Pos) {
        let (from, to) = (self.clamp(from), self.clamp(to));
        if to < from { (to, from) } else { (from, to) }
    }

    fn note_change(&mut self, line: usize) {
        while self.changes.last().is_some_and(|&(_, last)| last >= line) {
            self.changes.pop();
        }
        self.changes.push((self.revision, line));
    }
}

/// Turns CR LF and a lone CR in pasted text into LF (§9); the buffer writes its own break.
pub fn normalize_paste(text: &str) -> Cow<'_, str> {
    if !text.contains('\r') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A small deterministic generator (no dependency).
    pub struct Rng(pub u64);

    impl Rng {
        pub fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }

        pub fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }

        /// A text of up to `max` pieces from an alphabet with every kind of break and some odd characters.
        pub fn text(&mut self, max: usize) -> String {
            const PIECES: [&str; 10] = ["a", "b", "é", "\n", "\r\n", "\r", "\0", " ", "\t", "🙂"];
            let n = self.below(max + 1);
            (0..n).map(|_| PIECES[self.below(PIECES.len())]).collect()
        }

        /// A place that is valid in `buffer`.
        pub fn pos(&mut self, buffer: &Buffer) -> Pos {
            let line = self.below(buffer.line_count());
            let text = buffer.line(line);
            let bounds: Vec<usize> = (0..=text.len())
                .filter(|&i| text.is_char_boundary(i))
                .collect();
            Pos {
                line,
                col: bounds[self.below(bounds.len())],
            }
        }
    }

    /// The byte offset of a valid `pos` in `buffer.text()`.
    pub fn offset(buffer: &Buffer, pos: Pos) -> usize {
        let eol = buffer.eol().len();
        (0..pos.line)
            .map(|n| buffer.line(n).len() + eol)
            .sum::<usize>()
            + pos.col
    }

    pub fn lines(buffer: &Buffer) -> Vec<String> {
        (0..buffer.line_count())
            .map(|n| buffer.line(n).to_owned())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use proptest::prelude::*;

    fn pos(line: usize, col: usize) -> Pos {
        Pos { line, col }
    }

    fn owned(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| (*l).to_owned()).collect()
    }

    #[test]
    fn the_line_rule_table() {
        // (text, lines, crlf); a text that ends with a break ends with an empty line
        let table: &[(&str, &[&str], bool)] = &[
            ("", &[""], false),
            ("a", &["a"], false),
            ("a\n", &["a", ""], false),
            ("a\nb", &["a", "b"], false),
            ("a\nb\n", &["a", "b", ""], false),
            ("a\n\n", &["a", "", ""], false),
            ("\n", &["", ""], false),
            ("\n\n", &["", "", ""], false),
            ("\n\n\n", &["", "", "", ""], false),
            ("\r\n", &["", ""], true),
            ("\r\n\r\n", &["", "", ""], true),
            ("a\r\nb", &["a", "b"], true),
            ("a\r\nb\r\n", &["a", "b", ""], true),
            ("a\r\n\r\n", &["a", "", ""], true),
            ("a\r\n\tb\r\n\r\n", &["a", "\tb", "", ""], true),
            // a CR in the last line, which no LF follows, is a character even in CR LF mode
            ("a\r\nb\r", &["a", "b\r"], true),
            ("a\r\r\nb", &["a\r", "b"], true),
            // one LF without a CR makes the break LF and the CRs characters
            ("a\r\nb\nc", &["a\r", "b", "c"], false),
            ("a\nb\r\n", &["a", "b\r", ""], false),
            ("\n\r\n", &["", "\r", ""], false),
            ("\r\n\n", &["\r", "", ""], false),
            // no LF at all: LF mode, every CR stays
            ("\r", &["\r"], false),
            ("a\rb", &["a\rb"], false),
            ("\r\r", &["\r\r"], false),
            ("a\0b\nc\0", &["a\0b", "c\0"], false),
            ("\0", &["\0"], false),
            ("\0\r\n\0\r\n", &["\0", "\0", ""], true),
            ("é\n🙂", &["é", "🙂"], false),
        ];
        for &(text, want, crlf) in table {
            let b = Buffer::new(text);
            assert_eq!(lines(&b), owned(want), "lines of {text:?}");
            assert_eq!(b.crlf, crlf, "crlf of {text:?}");
            assert_eq!(b.text(), text, "round trip of {text:?}");
            assert_eq!(b.len(), text.len(), "len of {text:?}");
            assert_eq!(b.is_empty(), text.is_empty());
            assert_eq!(b.line_count(), want.len());
            assert_eq!(b.revision(), 0);
        }
    }

    #[test]
    fn round_trip_of_every_short_text() {
        // every text of up to 7 characters over an alphabet that has each break kind and a NUL
        const ALPHABET: [char; 5] = ['a', '\r', '\n', '\0', 'é'];
        let mut count = 0;
        for len in 0..=7u32 {
            for n in 0..ALPHABET.len().pow(len) {
                let mut n = n;
                let mut text = String::new();
                for _ in 0..len {
                    text.push(ALPHABET[n % ALPHABET.len()]);
                    n /= ALPHABET.len();
                }
                let b = Buffer::new(&text);
                assert_eq!(b.text(), text);
                assert_eq!(b.len(), text.len());
                assert!(b.line_count() >= 1);
                count += 1;
            }
        }
        assert_eq!(count, 97_656);
    }

    #[test]
    fn round_trip_of_generated_long_texts() {
        let mut rng = Rng(7);
        for _ in 0..3000 {
            let text = rng.text(60);
            let b = Buffer::new(&text);
            assert_eq!(b.text(), text);
            assert_eq!(b.len(), text.len());
            // a second pass over what was written gives the same buffer
            assert_eq!(Buffer::new(&b.text()), b);
        }
    }

    proptest! {
        #[test]
        fn round_trip_property(text in "[ab\\r\\n\\x00é\t]{0,40}") {
            let b = Buffer::new(&text);
            prop_assert_eq!(b.text(), text.clone());
            prop_assert_eq!(b.len(), text.len());
        }

        #[test]
        fn round_trip_of_any_string(text in any::<String>()) {
            prop_assert_eq!(Buffer::new(&text).text(), text);
        }
    }

    #[test]
    fn a_final_break_ends_with_an_empty_line() {
        assert_eq!(Buffer::new("a\n").line_count(), 2);
        assert_eq!(Buffer::new("a\n\n").line_count(), 3);
        assert_eq!(Buffer::new("").line_count(), 1);
        assert_eq!(Buffer::new("\n").line_count(), 2);
        assert_eq!(Buffer::new("a\nb\n").end(), pos(2, 0));
        assert_eq!(Buffer::new("a\nb").end(), pos(1, 1));
        assert_ne!(Buffer::new("a\n"), Buffer::new("a"));
        assert_ne!(Buffer::new("a\r\nb"), Buffer::new("a\nb"));
    }

    #[test]
    fn line_and_slice() {
        let b = Buffer::new("one\r\ntwo\r\nthree");
        assert_eq!(b.line(0), "one");
        assert_eq!(b.line(2), "three");
        assert_eq!(b.line(3), "");
        assert_eq!(b.slice(pos(0, 1), pos(0, 3)), "ne");
        assert_eq!(b.slice(pos(0, 1), pos(2, 2)), "ne\ntwo\nth");
        assert_eq!(b.slice(pos(2, 2), pos(0, 1)), "ne\ntwo\nth");
        assert_eq!(b.slice(pos(1, 0), pos(2, 0)), "two\n");
        assert_eq!(b.slice(pos(1, 1), pos(1, 1)), "");
        assert_eq!(b.slice(pos(0, 0), pos(9, 9)), "one\ntwo\nthree");
    }

    #[test]
    fn replace_inside_a_line_and_across_lines() {
        let mut b = Buffer::new("one\ntwo\nthree\n");
        assert_eq!(b.replace(pos(0, 1), pos(0, 2), "XYZ"), pos(0, 4));
        assert_eq!(b.text(), "oXYZe\ntwo\nthree\n");
        assert_eq!(b.replace(pos(0, 2), pos(2, 2), "-"), pos(0, 3));
        assert_eq!(b.text(), "oX-ree\n");
        assert_eq!(b.line_count(), 2);
        assert_eq!(b.replace(pos(0, 3), pos(0, 3), "a\nb\n\nc"), pos(3, 1));
        assert_eq!(b.text(), "oX-a\nb\n\ncree\n");
        assert_eq!(lines(&b), owned(&["oX-a", "b", "", "cree", ""]));
        assert_eq!(b.len(), b.text().len());
    }

    #[test]
    fn replace_writes_the_buffers_own_break() {
        let mut b = Buffer::new("a\r\nb\r\n");
        b.replace(pos(0, 1), pos(0, 1), "x\ny\nz");
        assert_eq!(b.text(), "ax\r\ny\r\nz\r\nb\r\n");
        assert_eq!(b.len(), b.text().len());
        let mut b = Buffer::new("a\nb");
        b.replace(pos(1, 1), pos(1, 1), "\n\n");
        assert_eq!(b.text(), "a\nb\n\n");
        let mut b = Buffer::new("");
        b.replace(pos(0, 0), pos(0, 0), "x\ny");
        assert_eq!(b.text(), "x\ny");
    }

    #[test]
    fn the_final_break_can_be_reached_deleted_and_inserted() {
        // delete the final break
        let mut b = Buffer::new("a\n");
        b.replace(pos(0, 1), pos(1, 0), "");
        assert_eq!(b.text(), "a");
        assert_eq!(b.line_count(), 1);
        // delete everything from a terminated text
        for text in ["a\n", "a\nb\n", "\n", "a\r\nb\r\n", "\n\n\n"] {
            let mut b = Buffer::new(text);
            b.replace(pos(0, 0), b.end(), "");
            assert_eq!(b.text(), "", "{text:?}");
            assert_eq!(b.line_count(), 1);
            assert!(b.is_empty());
        }
        // insert at the end of a loaded "a\n": the same as typing a, Enter, z
        let mut loaded = Buffer::new("a\n");
        let end = loaded.end();
        assert_eq!(end, pos(1, 0));
        loaded.replace(end, end, "z");
        let mut typed = Buffer::new("a");
        typed.replace(pos(0, 1), pos(0, 1), "\n");
        let end = typed.end();
        typed.replace(end, end, "z");
        assert_eq!(loaded.text(), "a\nz");
        assert_eq!(typed.text(), "a\nz");
        assert_eq!(loaded, typed);
        // the break is the loaded one, also for a final break typed in
        let mut b = Buffer::new("a\r\n");
        b.replace(pos(1, 0), pos(1, 0), "b\n");
        assert_eq!(b.text(), "a\r\nb\r\n");
    }

    #[test]
    fn a_paste_becomes_lf_and_is_written_with_the_buffers_break() {
        for (pasted, normal) in [
            ("a\r\nb", "a\nb"),
            ("a\rb", "a\nb"),
            ("a\r\n\r\nb\r", "a\n\nb\n"),
            ("a\r\r\nb", "a\n\nb"),
            ("\r", "\n"),
            ("\r\n", "\n"),
            ("plain\n\t界", "plain\n\t界"),
            ("", ""),
        ] {
            assert_eq!(normalize_paste(pasted), normal, "{pasted:?}");
            let mut crlf = Buffer::new("x\r\ny");
            crlf.replace(pos(0, 1), pos(0, 1), &normalize_paste(pasted));
            assert_eq!(
                crlf.text(),
                format!("x{}\r\ny", normal.replace('\n', "\r\n"))
            );
            let mut lf = Buffer::new("x\ny");
            lf.replace(pos(0, 1), pos(0, 1), &normalize_paste(pasted));
            assert_eq!(lf.text(), format!("x{normal}\ny"));
        }
        assert!(matches!(normalize_paste("no cr"), Cow::Borrowed(_)));
    }

    #[test]
    fn out_of_range_and_mid_character_places_are_clamped() {
        let b = Buffer::new("aé🙂\n\nlast");
        assert_eq!(b.clamp(pos(0, 0)), pos(0, 0));
        assert_eq!(b.clamp(pos(0, 1)), pos(0, 1));
        // inside é (bytes 1..3) and inside 🙂 (bytes 3..7): back to the start of the character
        assert_eq!(b.clamp(pos(0, 2)), pos(0, 1));
        assert_eq!(b.clamp(pos(0, 4)), pos(0, 3));
        assert_eq!(b.clamp(pos(0, 6)), pos(0, 3));
        assert_eq!(b.clamp(pos(0, 7)), pos(0, 7));
        assert_eq!(b.clamp(pos(0, 8)), pos(0, 7));
        assert_eq!(b.clamp(pos(0, usize::MAX)), pos(0, 7));
        assert_eq!(b.clamp(pos(1, 5)), pos(1, 0));
        assert_eq!(b.clamp(pos(3, 0)), pos(2, 4));
        assert_eq!(b.clamp(pos(usize::MAX, usize::MAX)), pos(2, 4));
        assert_eq!(b.end(), pos(2, 4));
    }

    #[test]
    fn no_call_panics_for_any_place() {
        let grid = [0, 1, 2, 3, 4, 5, 6, 7, 8, 100, usize::MAX - 1, usize::MAX];
        for text in ["", "aé🙂\n\nlast", "a\r\nb\r\n", "\0\r"] {
            for &(l1, c1, l2, c2) in &[(0, 0, 0, 0), (1, 2, 0, 5), (usize::MAX, 3, 1, usize::MAX)] {
                let mut b = Buffer::new(text);
                let before = b.text();
                let _ = b.slice(pos(l1, c1), pos(l2, c2));
                let _ = b.replace(pos(l1, c1), pos(l2, c2), "");
                assert!(b.text().len() <= before.len());
                assert_eq!(b.len(), b.text().len());
            }
            for &l in &grid {
                for &c in &grid {
                    let mut b = Buffer::new(text);
                    let p = pos(l, c);
                    let _ = b.line(l);
                    let _ = b.slice(p, b.end());
                    let end = b.replace(p, p, "é\nx");
                    assert!(end.line < b.line_count());
                    let _ = b.replace(b.end(), p, "");
                    let _ = b.replace(p, pos(usize::MAX, usize::MAX), "z");
                    assert_eq!(b.len(), b.text().len());
                    assert!(b.line_count() >= 1);
                }
            }
        }
    }

    #[test]
    fn a_swapped_range_is_the_same_range() {
        let mut a = Buffer::new("one\ntwo\nthree");
        let mut b = a.clone();
        a.replace(pos(0, 2), pos(2, 1), "|");
        b.replace(pos(2, 1), pos(0, 2), "|");
        assert_eq!(a, b);
        assert_eq!(a.text(), "on|hree");
    }

    #[test]
    fn advance_follows_the_text() {
        assert_eq!(pos(2, 3).advance(""), pos(2, 3));
        assert_eq!(pos(2, 3).advance("ab"), pos(2, 5));
        assert_eq!(pos(2, 3).advance("ab\n"), pos(3, 0));
        assert_eq!(pos(2, 3).advance("ab\ncd\né"), pos(4, 2));
        assert_eq!(pos(0, usize::MAX).advance("ab"), pos(0, usize::MAX));
    }

    #[test]
    fn revision_rises_by_one_per_change() {
        let mut b = Buffer::new("abc\ndef");
        assert_eq!(b.revision(), 0);
        b.replace(pos(0, 0), pos(0, 0), "x");
        assert_eq!(b.revision(), 1);
        b.replace(pos(1, 0), pos(1, 3), "");
        assert_eq!(b.revision(), 2);
        // nothing removed and nothing inserted is not a change
        b.replace(pos(1, 0), pos(1, 0), "");
        b.replace(pos(0, 2), pos(0, 2), "");
        assert_eq!(b.revision(), 2);
        // a clone goes on from the same revision
        let mut c = b.clone();
        c.replace(pos(0, 0), pos(0, 1), "y");
        assert_eq!((b.revision(), c.revision()), (2, 3));
    }

    #[test]
    fn first_changed_answers_for_any_earlier_revision() {
        let mut b = Buffer::new("l0\nl1\nl2\nl3\nl4\nl5");
        assert_eq!(b.first_changed(0), None);
        b.replace(pos(4, 1), pos(4, 1), "x"); // rev 1: line 4
        assert_eq!(b.first_changed(0), Some(4));
        assert_eq!(b.first_changed(1), None);
        b.replace(pos(2, 0), pos(2, 0), "y"); // rev 2: line 2
        assert_eq!(b.first_changed(0), Some(2));
        assert_eq!(b.first_changed(1), Some(2));
        assert_eq!(b.first_changed(2), None);
        b.replace(pos(5, 0), pos(5, 0), "z"); // rev 3: line 5
        assert_eq!(b.first_changed(0), Some(2));
        assert_eq!(b.first_changed(2), Some(5));
        assert_eq!(b.first_changed(3), None);
        assert_eq!(b.first_changed(99), None);
        // a replacement that changes no byte is no change
        let rev = b.revision();
        b.replace(pos(1, 0), pos(1, 2), "l1");
        b.replace(pos(1, 0), pos(2, 0), "l1\n");
        b.replace(pos(0, 0), b.end(), &b.text());
        assert_eq!(b.revision(), rev);
        assert_eq!(b.first_changed(rev), None);
        assert_eq!(b.first_changed(0), Some(2));
    }

    #[test]
    fn a_replacement_that_changes_no_byte_is_no_change() {
        for text in ["a\nb\nc", "a\r\nb\r\n", "", "x\n\ny", "é\n"] {
            let mut b = Buffer::new(text);
            b.replace(pos(0, 0), pos(0, 0), "q");
            let (rev, log) = (b.revision(), b.changes.clone());
            let all = b.text().replace("\r\n", "\n");
            let end = b.end();
            assert_eq!(b.replace(pos(0, 0), end, &all), end.advance(""));
            assert_eq!(b.replace(pos(0, 0), pos(0, 1), "q"), pos(0, 1));
            assert_eq!((b.revision(), &b.changes), (rev, &log), "{text:?}");
            assert_eq!(b.text(), format!("q{text}"));
        }
    }

    #[test]
    fn first_changed_when_the_last_empty_line_comes_and_goes() {
        let mut b = Buffer::new("a\nb");
        let r = b.revision();
        // a final break adds an empty last line
        b.replace(pos(1, 1), pos(1, 1), "\n");
        assert_eq!(b.text(), "a\nb\n");
        assert_eq!(b.first_changed(r), Some(2));
        let r = b.revision();
        // and removing it again
        b.replace(pos(1, 1), pos(2, 0), "");
        assert_eq!(b.text(), "a\nb");
        assert_eq!(b.first_changed(r), Some(2));
        assert_eq!(b.line_count(), 2);
        let r = b.revision();
        // typing in the empty last line of a terminated text
        let mut b = Buffer::new("a\n");
        b.replace(pos(1, 0), pos(1, 0), "z");
        assert_eq!(b.first_changed(0), Some(1));
        assert!(r > 0);
    }

    #[test]
    fn many_breaks_in_a_long_line_reserve_no_more_than_the_text() {
        let long = "x".repeat(512 * 1024);
        let mut b = Buffer::new(&long);
        b.replace(pos(0, 256 * 1024), pos(0, 256 * 1024), &"\n".repeat(1000));
        assert_eq!(b.line_count(), 1001);
        assert_eq!(b.len(), long.len() + 1000);
        let capacity: usize = b.lines.iter().map(String::capacity).sum();
        assert!(capacity <= 2 * b.len(), "{capacity} bytes reserved");
        let mut b = Buffer::new(&long);
        b.replace(pos(0, 100), pos(0, 200), &"ab\n".repeat(1000));
        let capacity: usize = b.lines.iter().map(String::capacity).sum();
        assert!(capacity <= 2 * b.len(), "{capacity} bytes reserved");
    }

    #[test]
    fn first_changed_after_many_edits() {
        let mut b = Buffer::new(&"line\n".repeat(500));
        // edits that go down the text: the first change stays the first one
        for i in 0..500 {
            b.replace(pos(i, 0), pos(i, 0), "x");
        }
        assert_eq!(b.revision(), 500);
        assert_eq!(b.first_changed(0), Some(0));
        assert_eq!(b.first_changed(1), Some(1));
        assert_eq!(b.first_changed(250), Some(250));
        assert_eq!(b.first_changed(499), Some(499));
        assert_eq!(b.first_changed(500), None);
        // edits that go up the text: every older revision sees the lowest line since
        let mut b = Buffer::new(&"line\n".repeat(500));
        for i in (0..500).rev() {
            b.replace(pos(i, 0), pos(i, 0), "x");
        }
        for since in 0..500 {
            assert_eq!(b.first_changed(since as u64), Some(0), "since {since}");
        }
        // the log stays small: one entry per distinct line, not per edit
        assert!(b.changes.len() <= 500);
        let mut b = Buffer::new("a");
        for _ in 0..10_000 {
            b.replace(pos(0, 0), pos(0, 0), "b");
        }
        assert_eq!(b.changes.len(), 1);
        assert_eq!(b.first_changed(0), Some(0));
    }

    #[test]
    fn first_changed_with_line_breaks() {
        let mut b = Buffer::new("a\nb\nc");
        let r = b.revision();
        // a break typed at the end of line 0: line 0 is the same, line 1 is new
        b.replace(pos(0, 1), pos(0, 1), "\nx");
        assert_eq!(b.first_changed(r), Some(1));
        let r = b.revision();
        // lines removed at the end
        b.replace(pos(2, 1), b.end(), "");
        assert_eq!(b.text(), "a\nx\nb");
        assert_eq!(b.first_changed(r), Some(3));
        let r = b.revision();
        b.replace(pos(1, 0), pos(2, 0), "");
        assert_eq!(b.text(), "a\nb");
        assert_eq!(b.first_changed(r), Some(1));
        b.replace(pos(0, 0), pos(1, 1), "");
        assert_eq!(b.text(), "");
        assert_eq!(b.first_changed(r), Some(0));
    }

    #[test]
    fn random_edits_agree_with_a_model_and_first_changed_is_safe() {
        let mut rng = Rng(99);
        for round in 0..60 {
            let mut b = Buffer::new(&rng.text(40));
            let mut snapshots = vec![(b.revision(), lines(&b))];
            let mut model = b.text();
            for _ in 0..120 {
                let (from, to) = (rng.pos(&b), rng.pos(&b));
                let (a, z) = if to < from { (to, from) } else { (from, to) };
                let insert = rng.text(6);
                let (oa, oz) = (offset(&b, a), offset(&b, z));
                let eol = b.eol();
                let written = insert.replace('\n', eol);
                model.replace_range(oa..oz, &written);
                let before = lines(&b);
                let rev = b.revision();
                assert_eq!(b.slice(a, z).replace('\n', eol), model_slice(&b, oa, oz));
                let end = b.replace(from, to, &insert);
                assert_eq!(b.text(), model, "round {round}");
                assert_eq!(b.len(), model.len());
                assert_eq!(end, a.advance(&insert));
                assert_eq!(offset(&b, end), oa + written.len());
                let after = lines(&b);
                let exact =
                    (0..before.len().max(after.len())).find(|&i| before.get(i) != after.get(i));
                match (b.first_changed(rev), exact) {
                    (None, None) => {}
                    (Some(k), Some(e)) => {
                        assert!(k <= e, "first_changed {k} past the first difference {e}")
                    }
                    (got, exact) => {
                        panic!("first_changed {got:?} but the lines differ at {exact:?}")
                    }
                }
                snapshots.push((b.revision(), after));
            }
            // for every earlier revision the lines before the answer are the lines of then
            let now = lines(&b);
            for (rev, then) in &snapshots {
                let exact = (0..then.len().max(now.len())).find(|&i| then.get(i) != now.get(i));
                match (b.first_changed(*rev), exact) {
                    (None, None) => {}
                    (Some(k), Some(e)) => {
                        assert!(k <= e);
                        assert_eq!(then[..k.min(then.len())], now[..k.min(now.len())]);
                    }
                    // edits that cancel each other leave the lines as they were; the answer is then only early
                    (Some(_), None) => {}
                    (None, Some(e)) => panic!("since {rev}: None but the lines differ at {e}"),
                }
            }
        }
    }

    fn model_slice(b: &Buffer, from: usize, to: usize) -> String {
        b.text()[from..to].to_owned()
    }

    #[test]
    fn equal_buffers_ignore_the_revision() {
        let mut a = Buffer::new("abc");
        a.replace(pos(0, 0), pos(0, 0), "x");
        a.replace(pos(0, 0), pos(0, 1), "");
        let b = Buffer::new("abc");
        assert_eq!(a, b);
        assert_ne!(a.revision(), b.revision());
    }
}
