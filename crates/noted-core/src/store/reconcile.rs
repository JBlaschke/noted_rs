//! The reconcile scan: finds edits made outside `noted` and journals them (D10, §5.3), using
//! the cache `.noted/index.json` of sizes, modification times and hashes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::hash::Hash;
use crate::path::DocPath;

/// The content of `.noted/index.json`. Rebuildable: losing it only costs hashing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct ScanCache {
    /// The schema of this file: 1.
    pub schema: u32,
    /// Per doc what the last scan saw.
    pub files: BTreeMap<DocPath, FileStamp>,
}

/// What a scan saw of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileStamp {
    /// Size in bytes.
    pub size: u64,
    /// Modification time in nanoseconds since the Unix epoch.
    pub mtime_ns: i128,
    /// The hash of the bytes at that time.
    pub hash: Hash,
}
