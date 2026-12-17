//! Wrap editable source by scalar display cells and paint the visible logical lines.

use crate::{
    editor::{Editor, buffer::Pos, highlight::HighlightCache, motion::Range},
    theme::Theme,
};
use noted_highlight::{Budget, Span};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Modifier, Style},
};
use std::cell::RefCell;
use unicode_width::UnicodeWidthChar;

fn cells(c: char, column: usize) -> usize {
    match c {
        '\t' => 4 - column % 4,
        c if c.is_control() => 2,
        c => c.width().unwrap_or(0),
    }
}

// Keep the logical column at each wrap: tab stops do not restart at the left edge.
#[derive(Clone, Copy)]
struct Row {
    line: usize,
    start: usize,
    end: usize,
    column: usize,
}

fn wrap(text: &str, line: usize, width: usize, cursor: Pos, rows: &mut Vec<Row>) {
    let mut row = Row {
        line,
        start: 0,
        end: 0,
        column: 0,
    };
    let mut column = 0;
    let mut word_start = true;
    for (byte, c) in text.char_indices() {
        let size = cells(c, column);
        let used = column - row.column;
        let mut need = size;
        if used > 0 && word_start && !c.is_whitespace() {
            // Move a whole word if it would fit on the next row; split longer words.
            let mut word = 0;
            for ch in text[byte..].chars().take_while(|c| !c.is_whitespace()) {
                word += cells(ch, column + word);
                if word > width {
                    break;
                }
            }
            if word <= width {
                need = word;
            }
        }
        if used > 0 && used + need > width {
            row.end = byte;
            rows.push(row);
            row.start = byte;
            row.column = column;
        }
        word_start = c.is_whitespace();
        column += size;
    }
    row.end = text.len();
    rows.push(row);
    if cursor
        == (Pos {
            line,
            col: text.len(),
        })
        && column - row.column >= width
    {
        rows.push(Row {
            start: text.len(),
            column,
            ..row
        });
    }
}

impl Row {
    fn paint(
        self,
        editor: &Editor,
        spans: &[Span],
        theme: &Theme,
        selection: Option<Range>,
        frame: &mut Frame,
        area: Rect,
    ) -> Option<Position> {
        let text = editor.buffer().line(self.line);
        let mut column = self.column;
        let mut previous = None;
        let mut cursor = None;
        let mut token = spans.partition_point(|s| s.end <= self.start);
        for (offset, c) in text[self.start..self.end].char_indices() {
            let pos = Pos {
                line: self.line,
                col: self.start + offset,
            };
            let width = cells(c, column);
            let x = area.x + (column - self.column).min(usize::from(area.width - 1)) as u16;
            let cell = Position::new(x, area.y);
            if pos == editor.cursor() {
                cursor = Some(cell);
            }
            while token < spans.len() && spans[token].end <= pos.col {
                token += 1;
            }
            let mut style = spans
                .get(token)
                .filter(|s| s.start <= pos.col)
                .map_or(Style::default(), |s| theme.syntax(s.kind));
            if c.is_control() && c != '\t' {
                style = style.patch(theme.dim());
            }
            if selection.is_some_and(|r| r.from <= pos && pos < r.to) {
                style = style.add_modifier(Modifier::UNDERLINED);
            }
            let buf = frame.buffer_mut();
            let available = usize::from(area.right() - x);
            match c {
                '\t' => {
                    buf.set_stringn(x, area.y, "    ", width.min(available), style);
                }
                c if c.is_control() => {
                    let caret = if c == '\x7f' {
                        '?'
                    } else {
                        char::from(b'@' + (c as u8 & 31))
                    };
                    buf.set_stringn(x, area.y, format!("^{caret}"), available, style);
                }
                c if width == 0 => {
                    if let Some(p) = previous {
                        let cell: &mut ratatui::buffer::Cell = &mut buf[p];
                        cell.set_symbol(&format!("{}{c}", cell.symbol()));
                    }
                }
                c if width <= available => {
                    buf[cell].set_char(c).set_style(style);
                }
                _ => (),
            }
            if width != 0 {
                previous = Some(cell);
            }
            column += width;
        }
        if editor.cursor()
            == (Pos {
                line: self.line,
                col: text.len(),
            })
            && self.end == text.len()
            && column - self.column < usize::from(area.width)
        {
            cursor = Some(Position::new(
                area.x + (column - self.column) as u16,
                area.y,
            ));
        }
        cursor
    }
}

/// Draws the editor and returns the visible cursor cell.
pub fn draw(
    editor: &Editor,
    cache: &RefCell<HighlightCache>,
    theme: &Theme,
    budget: &mut Budget,
    frame: &mut Frame,
    area: Rect,
) -> Option<Position> {
    if area.is_empty() {
        return None;
    }
    let cursor = editor.cursor();
    let height = usize::from(area.height);
    let buffer = editor.buffer();
    let mut rows = Vec::new();
    for line in cursor.line.saturating_sub(height - 1)..=cursor.line {
        wrap(
            buffer.line(line),
            line,
            usize::from(area.width),
            cursor,
            &mut rows,
        );
    }
    let cursor_row = rows.partition_point(|r| (r.line, r.start) <= (cursor.line, cursor.col)) - 1;
    let top = cursor_row.saturating_sub(height - 1);
    for line in cursor.line + 1..buffer.line_count() {
        if rows.len() - top >= height {
            break;
        }
        wrap(
            buffer.line(line),
            line,
            usize::from(area.width),
            cursor,
            &mut rows,
        );
    }
    let mut cache = cache.borrow_mut();
    let selection = editor.selection();
    let mut position = None;
    for (row, y) in rows[top..].iter().zip(area.y..area.bottom()) {
        let spans = cache.spans(buffer, row.line, budget).unwrap_or_default();
        let at = row.paint(
            editor,
            spans,
            theme,
            selection,
            frame,
            Rect {
                y,
                height: 1,
                ..area
            },
        );
        position = at.or(position);
    }
    position
}
