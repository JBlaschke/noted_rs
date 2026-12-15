//! The journal `.noted/changes.jsonl`: one JSON line per accepted change (D10, §4.6).

use std::io;
use std::path::Path;

use crate::store::Change;

/// Reads the journal file. A last line that is incomplete (a crash while appending) is ignored.
pub(crate) fn read(path: &Path) -> io::Result<Vec<Change>> {
    todo!()
}

/// Appends one line and flushes it. The caller holds the store lock.
pub(crate) fn append(path: &Path, change: &Change) -> io::Result<()> {
    todo!()
}
