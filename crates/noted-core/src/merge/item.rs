//! The merge of item files: key by key, stages and resources by id, the body by lines.

use crate::merge::Merged;

/// Merges three versions of an item file; the shortcuts on equal bytes were already taken.
pub(crate) fn merge(base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Merged {
    todo!()
}
