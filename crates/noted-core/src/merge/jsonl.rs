//! The merge of event logs: the union of lines by event id, sorted by (`at`, `id`).

use crate::merge::Merged;

/// Merges three versions of an event log; never a conflict.
pub(crate) fn merge(base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Merged {
    todo!()
}
