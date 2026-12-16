// Stub of WP-101a: WP-108d implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use super::buffer::Buffer;
use noted_highlight::{Budget, Span};
pub struct HighlightCache {}
impl HighlightCache {
    pub fn new(max_line: usize) -> HighlightCache {
        todo!()
    }
    pub fn spans(&mut self, buffer: &Buffer, line: usize, budget: &mut Budget) -> Option<&[Span]> {
        todo!()
    }
    pub fn behind(&self) -> bool {
        todo!()
    }
}
