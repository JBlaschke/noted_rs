use std::sync::Arc;

use noted_highlight::{Budget, DocState, Span};

use super::buffer::Buffer;

struct CachedLine {
    text: Box<str>,
    before: Arc<DocState>,
    after: Arc<DocState>,
    spans: Vec<Span>,
}

/// Cached highlighting along one buffer's edit history; start a new cache on reload.
pub struct HighlightCache {
    max_line: usize,
    revision: u64,
    line_count: usize,
    rows: Vec<Option<Box<CachedLine>>>,
    // Rows before `ready` are valid. From `suffix` to the end of the cache, text
    // matches and checkpoints are consecutive, but the incoming state may differ.
    ready: usize,
    suffix: usize,
    initial: Arc<DocState>,
    behind: bool,
}

impl HighlightCache {
    /// Starts a cache with the supplied line byte cutoff.
    pub fn new(max_line: usize) -> HighlightCache {
        HighlightCache {
            max_line,
            revision: 0,
            line_count: 0,
            rows: Vec::new(),
            ready: 0,
            suffix: 0,
            initial: Arc::new(DocState::new(max_line)),
            behind: false,
        }
    }

    fn align(&mut self, buffer: &Buffer, first: usize) {
        if first >= self.rows.len() {
            return;
        }
        self.ready = self.ready.min(first);
        let count = buffer.line_count();
        // Project the old cached rows by their distance from the document end,
        // even if the viewport never reached that end.
        if count > self.line_count {
            self.rows.splice(
                first..first,
                std::iter::repeat_with(|| None).take(count - self.line_count),
            );
        } else {
            let end = self.rows.len().min(first + (self.line_count - count));
            self.rows.drain(first..end);
        }

        self.suffix = self.rows.len();
        let mut next_state = None;
        for i in (self.ready..self.rows.len()).rev() {
            let Some(row) = &self.rows[i] else { break };
            // A previous draw may have stopped halfway through rebuilding, so
            // adjacent entries need not have come from one run of the grammar.
            if &*row.text != buffer.line(i)
                || next_state.is_some_and(|s| !Arc::ptr_eq(&row.after, s))
            {
                break;
            }
            self.suffix = i;
            next_state = Some(&row.before);
        }
    }

    /// Highlights up to the requested line within the draw budget.
    pub fn spans(&mut self, buffer: &Buffer, line: usize, budget: &mut Budget) -> Option<&[Span]> {
        if self.revision != buffer.revision() {
            if let Some(first) = buffer.first_changed(self.revision) {
                self.align(buffer, first);
            }
            self.revision = buffer.revision();
        }
        self.line_count = buffer.line_count();
        self.behind = false;
        if line >= self.line_count {
            return None;
        }
        while self.ready <= line {
            let i = self.ready;
            let before = self.rows[..i]
                .last()
                .and_then(Option::as_ref)
                .map_or(&self.initial, |r| &r.after);
            let text = buffer.line(i);
            if let Some(row) = self.rows.get(i).and_then(Option::as_ref) {
                if row.before == *before && (i >= self.suffix || &*row.text == text) {
                    self.ready = if i >= self.suffix {
                        self.rows.len()
                    } else {
                        i + 1
                    };
                    continue;
                }
            }
            if !budget.take(text.len().min(self.max_line).saturating_add(1)) {
                self.behind = true;
                return None;
            }
            let mut after = (**before).clone();
            let spans = after.line(text);
            let row = Some(Box::new(CachedLine {
                text: text.into(),
                before: Arc::clone(before),
                after: Arc::new(after),
                spans,
            }));
            if i == self.rows.len() {
                self.rows.push(row);
            } else {
                self.rows[i] = row;
            }
            self.ready += 1;
        }
        self.rows[line].as_ref().map(|r| r.spans.as_slice())
    }

    /// Whether the most recent request exhausted its budget.
    pub fn behind(&self) -> bool {
        self.behind
    }
}
