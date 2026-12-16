//! Logical-line motions, display columns and half-open operator ranges.

use super::buffer::{Buffer, Pos};
use unicode_width::UnicodeWidthChar;

/// A cursor motion; `Line` carries a one-based absolute line number.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordNext,
    WordBack,
    WordEnd,
    LineStart,
    FirstNonBlank,
    LineEnd,
    FirstLine,
    LastLine,
    Line(usize),
    SearchNext,
    SearchPrev,
}

/// A word, quoted interior, parenthesized interior or paragraph at the cursor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextObject {
    InnerWord,
    AWord,
    InnerQuote(char),
    InnerParen,
    InnerParagraph,
}

/// Half-open edit bounds; whole lines include the following break, or at EOF the preceding break if present.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Range {
    /// First position included in the edit.
    pub from: Pos,
    /// First position after the edit.
    pub to: Pos,
    /// First and last selected logical lines, inclusive, for a linewise operator.
    pub lines: Option<(usize, usize)>,
}

impl Range {
    /// Whether the operator addresses complete logical lines.
    pub fn linewise(&self) -> bool {
        self.lines.is_some()
    }
}

fn pos(line: usize, col: usize) -> Pos {
    Pos { line, col }
}

fn width(c: char, cell: usize) -> usize {
    if c == '\t' {
        4 - cell % 4
    } else if c.is_control() {
        2
    } else {
        c.width().unwrap_or(0)
    }
}

/// Return the zero-based display column of a clamped position.
pub fn display_col(buffer: &Buffer, at: Pos) -> usize {
    let at = buffer.clamp(at);
    buffer.line(at.line)[..at.col]
        .chars()
        .fold(0, |cell, c| cell.saturating_add(width(c, cell)))
}

/// Locate the character occupying a display cell, or the line end beyond the text.
pub fn at_display_col(buffer: &Buffer, line: usize, wanted: usize) -> Pos {
    let line = line.min(buffer.line_count() - 1);
    let text = buffer.line(line);
    let mut cell = 0usize;
    for (col, c) in text.char_indices() {
        cell = cell.saturating_add(width(c, cell));
        if wanted < cell {
            return pos(line, col);
        }
    }
    pos(line, text.len())
}

/// Clamp to a Normal-mode resting place (last character rather than end of a nonempty line).
pub fn normal_pos(buffer: &Buffer, at: Pos) -> Pos {
    let at = buffer.clamp(at);
    let text = buffer.line(at.line);
    if at.col == text.len() {
        pos(
            at.line,
            text.char_indices().next_back().map_or(0, |(i, _)| i),
        )
    } else {
        at
    }
}

// A break is one whitespace step between two legal positions, regardless of its stored bytes.
fn forward(b: &Buffer, p: Pos) -> Option<(char, Pos)> {
    if let Some(c) = b.line(p.line)[p.col..].chars().next() {
        Some((c, pos(p.line, p.col + c.len_utf8())))
    } else {
        (p.line + 1 < b.line_count()).then(|| ('\n', pos(p.line + 1, 0)))
    }
}
fn backward(b: &Buffer, p: Pos) -> Option<(char, Pos)> {
    if let Some(c) = b.line(p.line)[..p.col].chars().next_back() {
        Some((c, pos(p.line, p.col - c.len_utf8())))
    } else {
        p.line
            .checked_sub(1)
            .map(|l| ('\n', pos(l, b.line(l).len())))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Blank,
    Keyword,
    Other,
}
fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Blank
    } else if c.is_alphanumeric() || c == '_' {
        Class::Keyword
    } else {
        Class::Other
    }
}

type Step = fn(&Buffer, Pos) -> Option<(char, Pos)>;
fn skip(b: &Buffer, mut p: Pos, step: Step, kind: Class) -> Pos {
    while let Some((c, next)) = step(b, p) {
        if class(c) != kind {
            break;
        }
        p = next;
    }
    p
}
fn word(b: &Buffer, at: Pos, m: Motion) -> Pos {
    match m {
        Motion::WordBack => {
            let mut p = at;
            while let Some((c, prev)) = backward(b, p) {
                if !c.is_whitespace() {
                    break;
                }
                p = prev;
                if b.line(p.line).is_empty() {
                    return p;
                }
            }
            backward(b, p).map_or(p, |(c, _)| skip(b, p, backward, class(c)))
        }
        Motion::WordEnd => {
            let Some((_, next)) = forward(b, at) else {
                return at;
            };
            let p = skip(b, next, forward, Class::Blank);
            forward(b, p)
                .and_then(|(c, _)| backward(b, skip(b, p, forward, class(c))))
                .map_or(p, |(_, end)| end)
        }
        _ => {
            let Some((c, mut p)) = forward(b, at) else {
                return at;
            };
            if class(c) != Class::Blank {
                p = skip(b, p, forward, class(c));
            }
            while !b.line(p.line).is_empty() {
                let Some((c, next)) = forward(b, p) else {
                    break;
                };
                if !c.is_whitespace() {
                    break;
                }
                p = next;
            }
            p
        }
    }
}

// KMP retains overlapping literal matches and bounds work even for long repeated prefixes.
fn literal_search(b: &Buffer, at: Pos, needle: &str, count: usize, reverse: bool) -> Pos {
    if needle.is_empty() || needle.contains('\n') {
        return at;
    }
    let mut pattern = needle.as_bytes().to_vec();
    if reverse {
        pattern.reverse();
    }
    let mut prefix = vec![0; pattern.len()];
    let advance = |mut n: usize, byte: u8, prefix: &[usize]| {
        while n > 0 && pattern[n] != byte {
            n = prefix[n - 1];
        }
        n + usize::from(pattern[n] == byte)
    };
    for i in 1..pattern.len() {
        prefix[i] = advance(prefix[i - 1], pattern[i], &prefix);
    }
    let mut hits = Vec::new();
    let lines = b.line_count();
    for offset in 0..=lines {
        let delta = if reverse { lines - offset } else { offset };
        let line = (at.line + delta) % lines;
        let text = b.line(line).as_bytes();
        let mut start = 0;
        let mut end = text.len();
        // Split the starting line by match *start*, allowing matches that cross the split.
        if line == at.line {
            let split = at.col + usize::from(!reverse);
            if (offset == 0) == reverse {
                end = end.min(split.saturating_add(pattern.len() - 1));
            } else {
                start = split.min(end);
            }
        }
        let mut n = 0;
        for k in 0..end - start {
            let i = if reverse { end - 1 - k } else { start + k };
            n = advance(n, text[i], &prefix);
            if n == pattern.len() {
                let col = if reverse { i } else { i + 1 - n };
                if hits.len() + 1 == count {
                    return pos(line, col);
                }
                hits.push(pos(line, col));
                n = prefix[n - 1];
            }
        }
    }
    if hits.is_empty() {
        at
    } else {
        hits[(count - 1) % hits.len()]
    }
}

/// Move by a counted motion, returning an insertion position (possibly at line end).
pub fn motion(buffer: &Buffer, at: Pos, motion: Motion, count: usize, search: Option<&str>) -> Pos {
    let at = buffer.clamp(at);
    let count = count.max(1);
    let last = buffer.line_count() - 1;
    let text = buffer.line(at.line);
    match motion {
        Motion::Left => pos(
            at.line,
            text[..at.col]
                .char_indices()
                .rev()
                .nth(count - 1)
                .map_or(0, |(i, _)| i),
        ),
        Motion::Right => pos(
            at.line,
            text[at.col..]
                .char_indices()
                .nth(count)
                .map_or(text.len(), |(i, _)| at.col + i),
        ),
        Motion::Up | Motion::Down => {
            let line = if motion == Motion::Up {
                at.line.saturating_sub(count)
            } else {
                at.line.saturating_add(count).min(last)
            };
            if line == at.line {
                at
            } else {
                at_display_col(buffer, line, display_col(buffer, at))
            }
        }
        Motion::WordNext | Motion::WordBack | Motion::WordEnd => {
            let mut p = at;
            for _ in 0..count {
                let next = word(buffer, p, motion);
                if next == p {
                    break;
                }
                p = next;
            }
            p
        }
        Motion::LineStart => pos(at.line, 0),
        Motion::LineEnd => {
            let line = at.line.saturating_add(count - 1).min(last);
            pos(line, buffer.line(line).len())
        }
        Motion::FirstLine | Motion::LastLine | Motion::Line(_) | Motion::FirstNonBlank => {
            let line = match motion {
                Motion::FirstLine => 0,
                Motion::LastLine => last,
                Motion::Line(n) => n.saturating_sub(1).min(last),
                _ => at.line,
            };
            let text = buffer.line(line);
            pos(
                line,
                text.find(|c: char| !c.is_whitespace())
                    .unwrap_or(text.len()),
            )
        }
        Motion::SearchNext | Motion::SearchPrev => literal_search(
            buffer,
            at,
            search.unwrap_or(""),
            count,
            motion == Motion::SearchPrev,
        ),
    }
}

fn lines(b: &Buffer, first: usize, last: usize) -> Range {
    let from = pos(first, 0);
    let (from, to) = if last + 1 < b.line_count() {
        (from, pos(last + 1, 0))
    } else {
        (backward(b, from).map_or(from, |(_, p)| p), b.end())
    };
    Range {
        from,
        to,
        lines: Some((first, last)),
    }
}

/// Return one ordered, half-open operator range for the entire count.
pub fn range(
    buffer: &Buffer,
    at: Pos,
    motion: Motion,
    count: usize,
    search: Option<&str>,
) -> Range {
    let at = buffer.clamp(at);
    let dest = if motion == Motion::WordNext {
        let mut start = at;
        let mut end = at;
        for _ in 0..count.max(1) {
            start = end;
            let next = word(buffer, end, motion);
            if next == end {
                break;
            }
            end = next;
        }
        if end.line > start.line {
            if buffer.line(start.line).is_empty() {
                pos(start.line + 1, 0)
            } else {
                pos(start.line, buffer.line(start.line).len())
            }
        } else {
            end
        }
    } else {
        self::motion(buffer, at, motion, count, search)
    };
    let from = at.min(dest);
    let mut to = at.max(dest);
    match motion {
        Motion::Up | Motion::Down | Motion::FirstLine | Motion::LastLine | Motion::Line(_) => {
            return lines(buffer, from.line, to.line);
        }
        Motion::WordEnd | Motion::LineEnd => {
            if motion == Motion::WordEnd && to.col < buffer.line(to.line).len() {
                to = forward(buffer, to).map_or(to, |(_, p)| p);
            }
        }
        _ if from.line < to.line && to.col == 0 => {
            let last = to.line - 1;
            if buffer.line(from.line)[..from.col].trim().is_empty() {
                return lines(buffer, from.line, last);
            }
            to = pos(last, buffer.line(last).len());
        }
        _ => {}
    }
    Range {
        from,
        to,
        lines: None,
    }
}

fn paren(b: &Buffer, at: Pos) -> Option<(Pos, Pos)> {
    let mut p = at;
    let mut depth = 0usize;
    if !matches!(forward(b, p), Some(('(', _))) {
        let mut found = false;
        for _ in 0..b.len() {
            let (c, prev) = backward(b, p)?;
            p = prev;
            match c {
                '(' if depth == 0 => {
                    found = true;
                    break;
                }
                '(' => depth -= 1,
                ')' => depth += 1,
                _ => {}
            }
        }
        if !found {
            return None;
        }
    }
    let ('(', from) = forward(b, p)? else {
        return None;
    };
    p = from;
    for _ in 0..b.len() {
        let (c, next) = forward(b, p)?;
        match c {
            ')' if depth == 0 => return Some((from, p)),
            ')' => depth -= 1,
            '(' => depth += 1,
            _ => {}
        }
        p = next;
    }
    None
}

fn quote(text: &str, col: usize, delimiter: char) -> Option<(usize, usize)> {
    if !matches!(delimiter, '\'' | '"' | '`') {
        return None;
    }
    let mut open = None;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if c == delimiter && !escaped {
            if let Some(left) = open.take() {
                if (left..=i).contains(&col) {
                    return Some((left + 1, i));
                }
            } else {
                open = Some(i);
            }
        }
        escaped = c == '\\' && !escaped;
    }
    None
}

/// Select the text object containing the cursor, if present.
pub fn object(buffer: &Buffer, at: Pos, object: TextObject) -> Option<Range> {
    let at = buffer.clamp(at);
    let text = buffer.line(at.line);
    let (from, to) = match object {
        TextObject::InnerWord | TextObject::AWord => {
            let kind = class(text[at.col..].chars().next()?);
            let mut left = text[..at.col].trim_end_matches(|c| class(c) == kind).len();
            let rest = text[at.col..].trim_start_matches(|c| class(c) == kind);
            let mut end = pos(at.line, text.len() - rest.len());
            if object == TextObject::AWord {
                if kind == Class::Blank {
                    end = word(buffer, at, Motion::WordNext);
                    if let Some(c) = buffer.line(end.line)[end.col..].chars().next() {
                        end = skip(buffer, end, forward, class(c));
                    } else if !buffer.line(end.line).is_empty() {
                        return None;
                    }
                } else if rest.starts_with(char::is_whitespace) {
                    end.col = text.len() - rest.trim_start().len();
                } else {
                    left = text[..left].trim_end().len();
                }
            }
            (pos(at.line, left), end)
        }
        TextObject::InnerQuote(c) => {
            let (left, right) = quote(text, at.col, c)?;
            (pos(at.line, left), pos(at.line, right))
        }
        TextObject::InnerParen => paren(buffer, at)?,
        TextObject::InnerParagraph => {
            let blank = text.trim().is_empty();
            let mut first = at.line;
            let mut last = at.line;
            while first > 0 && buffer.line(first - 1).trim().is_empty() == blank {
                first -= 1;
            }
            while last + 1 < buffer.line_count() && buffer.line(last + 1).trim().is_empty() == blank
            {
                last += 1;
            }
            return Some(lines(buffer, first, last));
        }
    };
    Some(Range {
        from,
        to,
        lines: None,
    })
}
#[cfg(test)]
mod tests {
    use super::super::buffer::test_support::Rng;
    use super::Motion::*;
    use super::TextObject::*;
    use super::*;

    #[test]
    fn a_word_needs_a_word_or_empty_line_stop() {
        for (text, expected) in [
            ("a  ", None),
            ("a  \n  ", None),
            ("a  \n", Some("  \n")),
            ("a  \n  b c", Some("  \n  b")),
        ] {
            let b = Buffer::new(text);
            let selected = object(&b, pos(0, 1), AWord).map(|r| {
                assert_eq!(r.lines, None);
                b.slice(r.from, r.to)
            });
            assert_eq!(selected.as_deref(), expected);
            let blanks = object(&b, pos(0, 1), InnerWord).unwrap();
            assert_eq!(b.slice(blanks.from, blanks.to), "  ");
            let word = object(&b, pos(0, 0), AWord).unwrap();
            assert_eq!(b.slice(word.from, word.to), "a  ");
        }
    }

    #[test]
    fn counted_word_at_final_empty_line() {
        for sep in ["\n", "\r\n"] {
            for (col, count, selected, remaining) in [
                (2, 1, None, vec!["head", "  ", ""]),
                (2, 2, Some((1, 1)), vec!["head", ""]),
                (2, 1000, Some((1, 1)), vec!["head", ""]),
                (3, usize::MAX, None, vec!["head", "  t", ""]),
            ] {
                let mut b = Buffer::new(&["head", "  tail", ""].join(sep));
                let r = range(&b, pos(1, col), WordNext, count, None);
                assert_eq!(r.lines, selected);
                if let Some((first, last)) = r.lines {
                    assert_eq!(
                        (first..=last).map(|i| b.line(i)).collect::<Vec<_>>(),
                        ["  tail"]
                    );
                }
                b.replace(r.from, r.to, "");
                assert_eq!(b.text(), remaining.join(sep));
            }
        }
    }

    #[test]
    fn motion_table() {
        let b = Buffer::new("  α_5!! x\nx\n x\n");
        for (m, p, count, end) in [
            (Left, pos(0, 5), 2, pos(0, 2)),
            (Left, pos(1, 0), 8, pos(1, 0)),
            (Right, pos(0, 1), 2, pos(0, 4)),
            (Right, pos(1, 0), 2, pos(1, 1)),
            (Down, pos(0, 1), 2, pos(2, 1)),
            (Up, pos(2, 2), 2, pos(0, 2)),
            (WordNext, pos(0, 2), 2, pos(0, 9)),
            (WordBack, pos(1, 0), 2, pos(0, 6)),
            (WordEnd, pos(0, 2), 2, pos(0, 7)),
            (LineStart, pos(1, 1), 2, pos(1, 0)),
            (FirstNonBlank, pos(0, 0), 2, pos(0, 2)),
            (LineEnd, pos(0, 1), 2, pos(1, 1)),
            (FirstLine, pos(2, 1), 1, pos(0, 2)),
            (LastLine, pos(0, 1), 1, pos(3, 0)),
            (Line(3), pos(0, 1), 1, pos(2, 1)),
            (SearchNext, pos(0, 9), 2, pos(2, 1)),
            (SearchPrev, pos(1, 0), 2, pos(2, 1)),
        ] {
            assert_eq!(motion(&b, p, m, count, Some("x")), end, "{m:?}");
        }
    }

    #[test]
    fn motion_boundaries() {
        for (text, p, m, n, want) in [
            ("abc\nx", pos(0, 2), Up, 5, pos(0, 2)),
            ("x\nabc", pos(1, 2), Down, 5, pos(1, 2)),
            ("abc\nx", pos(0, 0), LineEnd, 100, pos(1, 1)),
            ("界🙂z", pos(0, 0), Right, 2, pos(0, 7)),
            ("\tX\n界界Y", pos(0, 1), Down, 1, pos(1, 6)),
            ("\tX\n界界Y", pos(1, 3), Up, 1, pos(0, 0)),
            ("foo\nbar", pos(1, 0), WordBack, 1, pos(0, 0)),
            ("foo\n\nbar", pos(2, 0), WordBack, 1, pos(1, 0)),
            ("foo\n\nbar", pos(0, 0), WordNext, 1, pos(1, 0)),
            ("foo\n\nbar", pos(0, 0), WordNext, 2, pos(2, 0)),
            ("foo\n\nbar", pos(0, 2), WordEnd, 1, pos(2, 2)),
            ("foo", pos(0, 0), WordBack, 100, pos(0, 0)),
            ("z x\ny", pos(0, 0), SearchNext, 1, pos(0, 0)),
        ] {
            assert_eq!(
                motion(&Buffer::new(text), p, m, n, Some("x\ny")),
                want,
                "{m:?}"
            );
        }
    }

    #[test]
    fn word_and_search_operator_edges() {
        for (text, p, m, n, removed, selected) in [
            ("foo bar\nbaz qux\n", pos(0, 4), WordNext, 1, "bar", None),
            (
                "foo bar\nbaz qux\n",
                pos(0, 0),
                WordNext,
                2,
                "foo bar",
                None,
            ),
            ("a\n", pos(0, 0), WordNext, 1, "a", None),
            ("a\n\n  b", pos(1, 0), WordNext, 1, "\n", Some((1, 1))),
            ("a  b", pos(0, 1), WordNext, 1, "  ", None),
            ("a  \nb", pos(0, 1), WordNext, 1, "  ", None),
            ("a\nb\n", pos(1, 0), WordBack, 1, "a\n", Some((0, 0))),
            ("a\nb\n", pos(1, 0), WordEnd, 1, "b\n", None),
            ("ab\nc d", pos(0, 1), WordEnd, 1, "b\nc", None),
            ("a界", pos(0, 0), WordEnd, 1, "a界", None),
            ("a\nbc", pos(0, 1), WordEnd, 1, "\nbc", None),
            ("a", pos(0, 1), WordEnd, 1, "", None),
            (" abc\nx", pos(0, 2), SearchNext, 1, "bc", None),
            (" abc\nx", pos(0, 1), SearchNext, 1, " abc\n", Some((0, 0))),
            (" ax\ny", pos(1, 0), SearchPrev, 1, "x", None),
        ] {
            let b = Buffer::new(text);
            let r = range(&b, p, m, n, Some("x"));
            assert_eq!(
                (b.slice(r.from, r.to), r.lines),
                (removed.to_owned(), selected),
                "{text:?} {m:?}"
            );
        }
    }

    #[test]
    fn linewise_bounds_name_the_deleted_lines() {
        for sep in ["\n", "\r\n"] {
            for n in [1, 2, 5] {
                for final_break in [false, true] {
                    let mut contents = vec!["x"; n];
                    if final_break {
                        *contents.last_mut().unwrap() = "";
                    }
                    let text = contents.join(sep);
                    for at in 0..n {
                        for (m, first, last) in [
                            (FirstLine, 0, at),
                            (LastLine, at, n - 1),
                            (Line(at + 1), at, at),
                        ] {
                            let mut b = Buffer::new(&text);
                            let r = range(&b, pos(at, 0), m, 1, None);
                            assert_eq!(r.lines, Some((first, last)));
                            let mut expected = contents.clone();
                            expected.drain(first..=last);
                            b.replace(r.from, r.to, "");
                            assert_eq!(b.text(), expected.join(sep));
                        }
                    }
                }
            }
        }
        let b = Buffer::new("\na");
        let all = range(&b, pos(0, 0), LastLine, 1, None);
        let last = range(&b, pos(1, 0), LastLine, 1, None);
        assert_eq!((all.from, all.to), (last.from, last.to));
        assert_ne!(all.lines, last.lines);
    }

    #[test]
    fn columns_and_resting_places() {
        let b = Buffer::new("界\t\0\r🙂e\u{301}\u{200b}z\ns\n0123456789abcdef\n");
        for (byte, cell) in [
            (0, 0),
            (3, 2),
            (4, 4),
            (5, 6),
            (6, 8),
            (10, 10),
            (11, 11),
            (13, 11),
            (16, 11),
            (17, 12),
        ] {
            assert_eq!(display_col(&b, pos(0, byte)), cell);
        }
        for (cell, byte) in [(1, 0), (3, 3), (5, 4), (7, 5), (9, 6), (11, 16), (12, 17)] {
            assert_eq!(at_display_col(&b, 0, cell), pos(0, byte));
        }
        let wanted = display_col(&b, pos(0, 6));
        assert_eq!(motion(&b, pos(0, 6), Down, 1, None), pos(1, 1));
        assert_eq!(at_display_col(&b, 2, wanted), pos(2, 8));
        assert_eq!(normal_pos(&b, pos(0, 17)), pos(0, 16));
        assert_eq!(normal_pos(&b, b.end()), b.end());
    }

    #[test]
    fn counted_operator_table() {
        let b = Buffer::new("é ab c\nd\ne\n");
        for (m, p, n, text, linewise) in [
            (WordNext, pos(0, 0), 2, "é ab ", false),
            (WordEnd, pos(0, 0), 2, "é ab c", false),
            (Left, pos(0, 3), 2, "é ", false),
            (Right, pos(0, 0), 2, "é ", false),
            (LineEnd, pos(0, 3), 2, "ab c\nd", false),
            (SearchNext, pos(0, 0), 1, "é ab c\n", true),
            (SearchPrev, pos(2, 0), 1, "d\n", true),
            (Line(2), pos(0, 3), 1, "é ab c\nd\n", true),
            (Up, pos(2, 0), 1, "d\ne\n", true),
            (Down, pos(1, 0), 1, "d\ne\n", true),
            (WordNext, pos(0, 0), 1000, "é ab c\nd\ne\n", true),
        ] {
            let r = range(&b, p, m, n, Some("d"));
            assert_eq!(
                (b.slice(r.from, r.to), r.linewise()),
                (text.to_owned(), linewise),
                "{m:?}"
            );
        }
    }

    #[test]
    fn whole_line_deletions() {
        for (text, first, count, removed, left) in [
            ("a\r\nb\r\nc", 0usize, 1usize, "a\n", "b\r\nc"),
            ("a\nb", 1, 1, "\nb", "a"),
            ("a\n", 1, 1, "\n", "a"),
            ("a", 0, 1, "a", ""),
            ("", 0, 1, "", ""),
            ("a\nb\nc\n", 1, 1000, "\nb\nc\n", "a"),
            ("a\nb", 0, 1000, "a\nb", ""),
        ] {
            let mut b = Buffer::new(text);
            let r = range(&b, pos(first, 0), Line(first + count), 1, None);
            assert_eq!(
                r.lines,
                Some((first, (first + count - 1).min(b.end().line)))
            );
            assert_eq!(b.slice(r.from, r.to), removed);
            b.replace(r.from, r.to, "");
            assert_eq!(b.text(), left);
        }
    }

    #[test]
    fn literal_search_wraps_and_counts_overlaps() {
        let b = Buffer::new("aaaA\naa.\n");
        for (m, p, needle, n, end) in [
            (SearchNext, pos(0, 0), "aa", usize::MAX, pos(0, 0)),
            (SearchPrev, pos(0, 0), "aa", 1, pos(1, 0)),
            (SearchPrev, pos(0, 1), "aa", 1, pos(0, 0)),
            (SearchNext, pos(0, 1), "aa", 1, pos(1, 0)),
            (SearchNext, pos(0, 3), ".", 1, pos(1, 2)),
            (SearchPrev, pos(1, 1), "A", 1, pos(0, 3)),
            (SearchNext, pos(0, 1), "", 2, pos(0, 1)),
            (SearchPrev, pos(0, 3), "aba", 1, pos(0, 3)),
        ] {
            assert_eq!(motion(&b, p, m, n, Some(needle)), end);
        }
    }

    #[test]
    fn literal_search_on_long_repeated_prefixes() {
        let prefix = "a".repeat(1 << 20);
        let b = Buffer::new(&format!("{prefix}界\n"));
        let needle = format!("{}界", "a".repeat(4096));
        for m in [SearchNext, SearchPrev] {
            assert_eq!(
                motion(&b, b.end(), m, usize::MAX, Some(&needle)),
                pos(0, prefix.len() - 4096)
            );
        }
    }

    #[test]
    fn text_object_table() {
        for (text, p, o, expected) in [
            (" é_4!!  b", pos(0, 2), InnerWord, Some("é_4")),
            ("é!!  b", pos(0, 3), AWord, Some("!!  ")),
            ("a b", pos(0, 1), InnerWord, Some(" ")),
            ("a  b", pos(0, 2), InnerWord, Some("  ")),
            ("a  b", pos(0, 2), AWord, Some("  b")),
            ("a  \n  b c", pos(0, 1), AWord, Some("  \n  b")),
            ("a  \n\nb", pos(0, 1), AWord, Some("  \n")),
            ("foo bar", pos(0, 4), AWord, Some(" bar")),
            ("", pos(0, 0), InnerWord, None),
            ("xax", pos(0, 1), InnerQuote('x'), None),
            (r#""\\""#, pos(0, 2), InnerQuote('"'), Some(r"\\")),
            (")(", pos(0, 0), InnerParen, None),
            (")(", pos(0, 1), InnerParen, None),
            ("())", pos(0, 2), InnerParen, None),
            ("x (a)", pos(0, 0), InnerParen, None),
            (
                "a\n  \n\t\n\nb",
                pos(3, 0),
                InnerParagraph,
                Some("  \n\t\n\n"),
            ),
            ("a\n", pos(1, 0), AWord, None),
            ("\"a\\\"b\"", pos(0, 2), InnerQuote('"'), Some("a\\\"b")),
            ("''", pos(0, 1), InnerQuote('\''), Some("")),
            ("`α`", pos(0, 0), InnerQuote('`'), Some("α")),
            ("'x", pos(0, 1), InnerQuote('\''), None),
            ("(a(é)\nb)", pos(0, 5), InnerParen, Some("é")),
            ("(a(é)\nb)", pos(1, 0), InnerParen, Some("a(é)\nb")),
            ("(a", pos(0, 1), InnerParen, None),
            ("\na\nb\n\t", pos(2, 0), InnerParagraph, Some("a\nb\n")),
            ("a\n \n", pos(1, 0), InnerParagraph, Some("\n \n")),
        ] {
            let b = Buffer::new(text);
            let result = object(&b, p, o);
            assert_eq!(
                result.map(|r| b.slice(r.from, r.to)).as_deref(),
                expected,
                "{text:?} {o:?}"
            );
            if let Some(r) = result {
                assert_eq!(r.linewise(), o == InnerParagraph);
            }
        }
    }

    #[test]
    fn clamped_positions_and_ordered_ranges() {
        let mut rng = Rng(108);
        for _ in 0..400 {
            let b = Buffer::new(&rng.text(24));
            let p = match rng.below(3) {
                0 => pos(usize::MAX, usize::MAX),
                1 => pos(rng.below(b.line_count()), rng.below(16)),
                _ => rng.pos(&b),
            };
            let count = [0, 1, 3, usize::MAX][rng.below(4)];
            let check = |p| assert_eq!(b.clamp(p), p);
            let check_range = |r: Range| {
                check(r.from);
                check(r.to);
                assert!(r.from <= r.to);
            };
            check(normal_pos(&b, p));
            check(at_display_col(&b, p.line, display_col(&b, p)));
            check(at_display_col(&b, p.line, count));
            for m in [
                Left,
                Right,
                Up,
                Down,
                WordNext,
                WordBack,
                WordEnd,
                LineStart,
                FirstNonBlank,
                LineEnd,
                FirstLine,
                LastLine,
                Line(count),
                SearchNext,
                SearchPrev,
            ] {
                check(motion(&b, p, m, count, Some("🙂")));
                check_range(range(&b, p, m, count, Some("🙂")));
            }
            for o in [
                InnerWord,
                AWord,
                InnerQuote('\0'),
                InnerQuote('"'),
                InnerParen,
                InnerParagraph,
            ] {
                if let Some(r) = object(&b, p, o) {
                    check_range(r);
                }
            }
        }
    }
}
