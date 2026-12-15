//! Blobs: `blobs/<aa>/<sha256>` and the description doc beside it (D16, §4.6).

use std::io;

use serde::{Deserialize, Serialize};

use crate::hash::Hash;
use crate::item::FormatError;
use crate::store::StoreError;

/// The content of `blobs/<aa>/<sha256>.json`. Immutable once written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobMeta {
    /// The schema of this file: 1.
    pub schema: u32,
    /// The hash of the blob's bytes; equals the file name.
    pub sha256: Hash,
    /// The size of the blob in bytes.
    pub size: u64,
    /// The media type without parameters, for example `text/html`.
    pub media_type: String,
    /// A file name to offer when the blob is downloaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
}

impl BlobMeta {
    /// Reads a description doc.
    pub fn parse(bytes: &[u8]) -> Result<BlobMeta, FormatError> {
        todo!()
    }

    /// Writes the description doc: one line of JSON with the keys in the order of the fields,
    /// and a final newline.
    pub fn to_bytes(&self) -> Vec<u8> {
        todo!()
    }
}

/// A blob that is being written in pieces. The bytes go to a temporary file in the store and
/// are hashed on the way; more than [`crate::limits::MAX_BLOB_BYTES`] is refused.
///
/// Dropping the writer without [`BlobWriter::finish`] discards the bytes.
#[derive(Debug)]
pub struct BlobWriter {
    file: tempfile::NamedTempFile,
    hasher: crate::hash::Hasher,
    size: u64,
}

impl BlobWriter {
    /// Ends the blob and moves it into place. With `expect`, a different hash discards the
    /// bytes and gives [`StoreError::BlobMismatch`].
    pub fn finish(self, expect: Option<&Hash>) -> Result<Hash, StoreError> {
        todo!()
    }

    /// The number of bytes written so far.
    pub fn size(&self) -> u64 {
        self.size
    }
}

impl io::Write for BlobWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        todo!()
    }

    fn flush(&mut self) -> io::Result<()> {
        todo!()
    }
}
