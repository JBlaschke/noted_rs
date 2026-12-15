//! Splitting and joining the `+++` front matter of an item file (§4.2).

// Stub of WP-00: WP-11 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use crate::item::FormatError;

/// The line that opens and closes the front matter.
pub const FENCE: &str = "+++";

/// Splits the text of an item file into the TOML between the `+++` lines and the body.
///
/// Accepts a BOM and CRLF line endings. One empty line after the closing `+++` is not part of
/// the body.
pub fn split(text: &str) -> Result<(&str, &str), FormatError> {
    todo!()
}

/// Joins front matter (TOML that ends with a newline) and body into the text of an item file:
/// `+++`, the front matter, `+++` and, when the body is not empty, an empty line and the body.
pub fn join(front: &str, body: &str) -> String {
    todo!()
}
