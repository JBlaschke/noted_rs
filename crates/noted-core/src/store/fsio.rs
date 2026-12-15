//! File primitives of the store: atomic replacement and the advisory lock (§4.1).

use std::io;
use std::path::Path;

/// Replaces `path` atomically: writes a temporary file in the same directory, flushes it and
/// renames it over `path`. Creates missing parent directories.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    todo!()
}

/// The advisory lock on `.noted/lock`, held for one write. Released when dropped.
#[derive(Debug)]
pub(crate) struct Lock {
    file: std::fs::File,
}

impl Lock {
    /// Takes the lock of the store in `store_dir`, waiting for other processes.
    pub(crate) fn acquire(store_dir: &Path) -> io::Result<Lock> {
        todo!()
    }
}
