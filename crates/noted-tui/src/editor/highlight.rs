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
            if let Some(row) = self.rows.get(i).and_then(Option::as_ref)
                && row.before == *before
                && (i >= self.suffix || row.text.as_ref() == text)
            {
                self.ready = if i >= self.suffix {
                    self.rows.len()
                } else {
                    i + 1
                };
                continue;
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
                after: if after == **before {
                    Arc::clone(before)
                } else {
                    Arc::new(after)
                },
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::buffer::Pos;
    use noted_core::limits::{HIGHLIGHT_MAX_BYTES, HIGHLIGHT_MAX_LINE_BYTES};
    use noted_highlight::TokenKind;
    use proptest::prelude::*;

    fn pos(line: usize, col: usize) -> Pos {
        Pos { line, col }
    }

    fn check_all(cache: &mut HighlightCache, buffer: &Buffer) {
        let mut fresh = DocState::new(cache.max_line);
        for i in 0..buffer.line_count() {
            let expected = fresh.line(buffer.line(i));
            assert_eq!(
                cache.spans(buffer, i, &mut Budget::bytes(usize::MAX)),
                Some(expected.as_slice()),
                "line {i}"
            );
        }
    }

    #[test]
    fn exact_line_charges_and_resumable_denial() {
        let b = Buffer::new("界\r\n\r\n");
        let mut cache = HighlightCache::new(usize::MAX);
        assert!(cache.spans(&b, 0, &mut Budget::bytes(3)).is_none());
        assert!(cache.behind());
        assert!(cache.spans(&b, 2, &mut Budget::bytes(5)).is_none());
        assert!(cache.behind());
        assert_eq!(
            cache.spans(&b, 1, &mut Budget::bytes(0)),
            Some([].as_slice())
        );
        assert!(!cache.behind());
        assert_eq!(
            cache.spans(&b, 2, &mut Budget::bytes(1)),
            Some([].as_slice())
        );
        assert!(cache.spans(&b, usize::MAX, &mut Budget::bytes(0)).is_none());
        assert!(!cache.behind());

        let b = Buffer::new("");
        let mut cache = HighlightCache::new(0);
        assert!(cache.spans(&b, 0, &mut Budget::bytes(0)).is_none());
        assert_eq!(
            cache.spans(&b, 0, &mut Budget::bytes(1)),
            Some([].as_slice())
        );
        let b = Buffer::new("é\n");
        let mut cache = HighlightCache::new(0);
        let mut two_lines = Budget::bytes(2);
        assert!(cache.spans(&b, 0, &mut two_lines).is_some());
        // An abundant draw still stops at its requested line.
        assert!(cache.spans(&b, 1, &mut Budget::bytes(0)).is_none());
        assert!(cache.spans(&b, 1, &mut two_lines).is_some());
    }

    #[test]
    fn top_edits_charge_only_lines_before_reconvergence() {
        let mut b = Buffer::new(&format!(
            "```rust\n{}```\nuncached",
            "fn f() {}\n".repeat(80)
        ));
        let mut cache = HighlightCache::new(100);
        let last = 79;
        assert!(
            cache
                .spans(&b, last, &mut Budget::bytes(usize::MAX))
                .is_some()
        );
        b.replace(pos(82, 0), b.end(), "far below");
        assert!(cache.spans(&b, last, &mut Budget::bytes(0)).is_some());
        b.replace(pos(2, 3), pos(2, 4), "changed");
        let mut one_line = Budget::bytes(b.line(2).len() + 1);
        assert!(cache.spans(&b, last, &mut one_line).is_some());
        assert!(!one_line.take(1));

        let added = "// inserted\n";
        b.replace(pos(2, 0), pos(2, 0), added);
        assert!(
            cache
                .spans(&b, last + 1, &mut Budget::bytes(added.len()))
                .is_some()
        );
        b.replace(pos(2, 0), pos(3, 0), "");
        assert!(cache.spans(&b, last, &mut Budget::bytes(0)).is_some());
        check_all(&mut cache, &b);
    }

    #[test]
    fn changed_fence_and_edits_across_pending_suffix() {
        let mut b = Buffer::new("```rust\nfn f() {}\n/*\nbody\n*/\n```\n# end\n");
        let mut cache = HighlightCache::new(32);
        check_all(&mut cache, &b);
        let colored = cache.spans(&b, 1, &mut Budget::bytes(0)).unwrap().to_vec();
        b.replace(pos(0, 3), pos(0, 7), "unknown");
        assert!(
            cache
                .spans(&b, 6, &mut Budget::bytes(b.line(0).len() + 1))
                .is_none()
        );
        let plain = cache
            .spans(&b, 1, &mut Budget::bytes(b.line(1).len() + 1))
            .unwrap();
        assert_ne!(plain, colored);
        assert!(plain.iter().all(|s| s.kind == TokenKind::Plain));

        // Line 1 reconverges, but its successor still belongs to the old Rust run.
        b.replace(pos(0, 3), pos(0, 10), "unlisted");
        assert!(
            cache
                .spans(&b, 2, &mut Budget::bytes(b.line(0).len() + 1))
                .is_none()
        );

        b.replace(pos(5, 0), pos(5, 3), "still fenced");
        b.replace(pos(1, 0), pos(1, 0), "prefix\n");
        assert!(cache.spans(&b, 7, &mut Budget::bytes(7)).is_none());
        b.replace(pos(0, 3), pos(0, usize::MAX), "rust");
        check_all(&mut cache, &b);
        b.replace(pos(3, 0), pos(3, 2), "//");
        check_all(&mut cache, &b);
    }

    #[test]
    fn long_open_close_and_quote_depth_change_advance_doc_state() {
        let b = Buffer::new(
            "> ```rust      \n> fn f(){}\n> ```          \n# heading\n> ```rust\nlong unquoted text\n# heading",
        );
        let mut cache = HighlightCache::new(10);
        check_all(&mut cache, &b);
        for row in [0, 2, 5] {
            let spans = cache.spans(&b, row, &mut Budget::bytes(0)).unwrap();
            assert_eq!(
                spans,
                [Span {
                    start: 0,
                    end: b.line(row).len(),
                    kind: TokenKind::Plain
                }]
            );
        }
        for (row, kind) in [
            (1, TokenKind::Keyword),
            (3, TokenKind::Heading),
            (6, TokenKind::Heading),
        ] {
            assert!(
                cache
                    .spans(&b, row, &mut Budget::bytes(0))
                    .unwrap()
                    .iter()
                    .any(|s| s.kind == kind)
            );
        }
    }

    #[test]
    fn two_draws_reach_rust_after_150_kib_line_in_900_kib() {
        let code = "fn answer() -> u32 { 42 }";
        let mut text = String::from("~~~unknown\n");
        let short = format!("{}\n", "s".repeat(1023));
        while text.len() + short.len() + 4 < HIGHLIGHT_MAX_BYTES {
            text.push_str(&short);
        }
        text.push_str("~~~\n");
        assert!((1..HIGHLIGHT_MAX_LINE_BYTES).contains(&(HIGHLIGHT_MAX_BYTES - text.len())));
        let long = text.bytes().filter(|&b| b == b'\n').count();
        let mut without_long = DocState::new(HIGHLIGHT_MAX_LINE_BYTES);
        for line in text.lines() {
            without_long.line(line);
        }
        without_long.line("```rust");
        let expected = without_long.line(code);
        assert!(expected.iter().any(|s| s.kind == TokenKind::Keyword));
        text.extend(std::iter::repeat_n('x', 150 * 1024));
        text.push_str("\n```rust\n");
        text.push_str(code);
        text.push_str("\n```\n");
        text.extend(std::iter::repeat_n('z', 900 * 1024 - text.len()));
        let b = Buffer::new(&text);
        assert_eq!(b.len(), 900 * 1024);
        let mut cache = HighlightCache::new(HIGHLIGHT_MAX_LINE_BYTES);
        assert!(
            cache
                .spans(&b, long + 2, &mut Budget::bytes(HIGHLIGHT_MAX_BYTES))
                .is_none()
        );
        assert!(cache.behind());
        assert_eq!(
            cache.spans(&b, long + 2, &mut Budget::bytes(HIGHLIGHT_MAX_BYTES)),
            Some(expected.as_slice())
        );
        assert!(!cache.behind());
        assert_eq!(
            cache.spans(&b, long, &mut Budget::bytes(0)).unwrap(),
            [Span {
                start: 0,
                end: 150 * 1024,
                kind: TokenKind::Plain
            }]
        );
    }

    proptest! {
        #[test]
        fn edits_match_fresh_doc_state(
            max_line in 0usize..40,
            crlf in any::<bool>(),
            edits in prop::collection::vec((any::<u8>(), any::<u8>(), any::<u8>(), any::<u8>(), 0usize..9, any::<u8>(), 0usize..48), 1..18),
        ) {
            let eol = if crlf { "\r\n" } else { "\n" };
            let mut b = Buffer::new(&["# é", "```rust", "/*", "body", "*/", "```", ""].join(eol));
            let mut cache = HighlightCache::new(max_line);
            check_all(&mut cache, &b);
            let mut full_cache = HighlightCache::new(max_line);
            for (start_row, start_col, end_row, end_col, which, target, bytes) in edits {
                let point = |row: u8, col: u8| {
                    let line = usize::from(row) % b.line_count();
                    pos(line, usize::from(col) % (b.line(line).len() + 1))
                };
                let insert = ["", "\n", "\0\r界", "\n```rust\n", "/*", "*/", "\n> ~~~py\n", "# é", "\n\n"][which];
                b.replace(point(start_row, start_col), point(end_row, end_col), insert);
                check_all(&mut full_cache, &b);
                let target = usize::from(target) % b.line_count();
                let mut fresh = DocState::new(max_line);
                for i in 0..target { fresh.line(b.line(i)); }
                let expected = fresh.line(b.line(target));
                if let Some(actual) = cache.spans(&b, target, &mut Budget::bytes(bytes)) {
                    prop_assert_eq!(actual, expected);
                } else {
                    prop_assert!(cache.behind());
                }
            }
            check_all(&mut cache, &b);
        }
    }
}
