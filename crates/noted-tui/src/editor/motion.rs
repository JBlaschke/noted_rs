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
    /// Whether the operator addresses complete logical lines.
    pub linewise: bool,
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
            let p = skip(b, at, backward, Class::Blank);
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
            let p = forward(b, at).map_or(at, |(c, _)| skip(b, at, forward, class(c)));
            skip(b, p, forward, Class::Blank)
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
pub fn motion(
    buffer: &Buffer,
    at: Pos,
    motion: Motion,
    count: usize,
    search: Option<&str>,
) -> Pos {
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
        linewise: true,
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
    let dest = self::motion(buffer, at, motion, count, search);
    let from = at.min(dest);
    let mut to = at.max(dest);
    match motion {
        Motion::Up | Motion::Down | Motion::FirstLine | Motion::LastLine | Motion::Line(_) => {
            return lines(buffer, from.line, to.line);
        }
        Motion::WordEnd if to.col < buffer.line(to.line).len() => {
            to = forward(buffer, to).map_or(to, |(_, p)| p);
        }
        _ => {}
    }
    Range {
        from,
        to,
        linewise: false,
    }
}

fn paren(b: &Buffer, at: Pos) -> Option<(Pos, Pos)> {
    let mut p = at;
    let mut depth = 0usize;
    if !matches!(forward(b, p), Some(('(', _))) {
        loop {
            let (c, prev) = backward(b, p)?;
            p = prev;
            match c {
                '(' if depth == 0 => break,
                '(' => depth -= 1,
                ')' => depth += 1,
                _ => {}
            }
        }
    }
    let (_, from) = forward(b, p)?;
    p = from;
    loop {
        let (c, next) = forward(b, p)?;
        match c {
            ')' if depth == 0 => return Some((from, p)),
            ')' => depth -= 1,
            '(' => depth += 1,
            _ => {}
        }
        p = next;
    }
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
            if kind == Class::Blank {
                return None;
            }
            let from = skip(buffer, at, backward, kind);
            let mut to = skip(buffer, at, forward, kind);
            if object == TextObject::AWord {
                to.col += text[to.col..].len() - text[to.col..].trim_start().len();
            }
            (from, to)
        }
        TextObject::InnerQuote(c) => {
            let (left, right) = quote(text, at.col, c)?;
            (pos(at.line, left), pos(at.line, right))
        }
        TextObject::InnerParen => paren(buffer, at)?,
        TextObject::InnerParagraph => {
            if text.trim().is_empty() {
                return None;
            }
            let mut first = at.line;
            let mut last = at.line;
            while first > 0 && !buffer.line(first - 1).trim().is_empty() {
                first -= 1;
            }
            while last + 1 < buffer.line_count() && !buffer.line(last + 1).trim().is_empty() {
                last += 1;
            }
            return Some(lines(buffer, first, last));
        }
    };
    Some(Range {
        from,
        to,
        linewise: false,
    })
}
