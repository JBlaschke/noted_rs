// Stub of WP-101a: WP-108d implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use super::buffer::Buffer;
use noted_highlight::{Budget, Span};
/// Cached line states and highlighted spans for one buffer.
pub struct HighlightCache {
    _private: (),
}
impl HighlightCache {
    /// Starts a cache with the supplied line byte cutoff.
    pub fn new(max_line: usize) -> HighlightCache {
        todo!()
    }
    /// Highlights up to the requested line within the draw budget.
    pub fn spans(&mut self, buffer: &Buffer, line: usize, budget: &mut Budget) -> Option<&[Span]> {
        todo!()
    }
    /// Whether the most recent request exhausted its budget.
    pub fn behind(&self) -> bool {
        todo!()
    }
}
