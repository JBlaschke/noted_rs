//! The merge of config and workflow files: top-level key by top-level key.

use crate::merge::Merged;

/// Merges three versions of a TOML doc; the shortcuts on equal bytes were already taken.
pub(crate) fn merge(base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Merged {
    todo!()
}
