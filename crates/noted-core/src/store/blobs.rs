//! Blobs: `blobs/<aa>/<sha256>` and the description doc beside it (D16, §4.6).

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::hash::Hash;
use crate::item::FormatError;
use crate::limits::MAX_BLOB_BYTES;
use crate::path::DocPath;
use crate::store::{StoreError, fsio};
use crate::workflow::{field_error, utf8_text};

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
        let meta: Self = serde_json::from_str(utf8_text(bytes)?)
            .map_err(|e| field_error("description", &e.to_string()))?;
        if meta.schema != crate::config::SCHEMA {
            return Err(field_error("schema", "unsupported blob description schema"));
        }
        if meta.size > MAX_BLOB_BYTES {
            return Err(field_error("size", "exceeds the blob size limit"));
        }
        if !meta
            .media_type
            .split_once('/')
            .is_some_and(|(ty, sub)| token(ty) && token(sub))
        {
            return Err(field_error(
                "media_type",
                "expected a media type without parameters",
            ));
        }
        Ok(meta)
    }

    /// Writes the description doc: one line of JSON with the keys in the order of the fields,
    /// and a final newline.
    pub fn to_bytes(&self) -> Vec<u8> {
        // Only primitive fields with string keys are serialized into this Vec.
        let mut bytes = serde_json::to_vec(self).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }
}

fn token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

pub(super) fn blob_path(hash: &Hash) -> PathBuf {
    Path::new(DocPath::blob_meta(hash).as_str()).with_extension("")
}

/// A blob that is being written in pieces. The bytes go to a temporary file in the store and
/// are hashed on the way; more than [`crate::limits::MAX_BLOB_BYTES`] is refused.
///
/// Dropping the writer without [`BlobWriter::finish`] discards the bytes.
#[derive(Debug)]
pub struct BlobWriter {
    dir: PathBuf,
    file: tempfile::NamedTempFile,
    hasher: crate::hash::Hasher,
    size: u64,
    too_large: bool,
}

impl BlobWriter {
    pub(super) fn new(dir: &Path) -> io::Result<Self> {
        let parent = fsio::create_dir(dir, Path::new("blobs"))?;
        Ok(Self {
            dir: dir.into(),
            file: tempfile::NamedTempFile::new_in(parent)?,
            hasher: Default::default(),
            size: 0,
            too_large: false,
        })
    }
    /// Ends the blob and moves it into place. With `expect`, a different hash discards the
    /// bytes and gives [`StoreError::BlobMismatch`].
    pub fn finish(self, expect: Option<&Hash>) -> Result<Hash, StoreError> {
        self.finish_with_status(expect).map(|(hash, _)| hash)
    }

    /// Returns the verified hash and whether this writer installed or repaired the blob.
    pub fn finish_with_status(self, expect: Option<&Hash>) -> Result<(Hash, bool), StoreError> {
        if self.too_large {
            return Err(StoreError::TooLarge {
                limit: MAX_BLOB_BYTES,
            });
        }
        let found = self.hasher.finish();
        if let Some(&expected) = expect
            && expected != found
        {
            return Err(StoreError::BlobMismatch { expected, found });
        }
        let _lock = fsio::Lock::acquire(&self.dir)?;
        let path = fsio::file_path(&self.dir, &blob_path(&found))?;
        if let Some(existing) = fsio::optional(File::open(&path))?
            && existing.metadata()?.len() == self.size
            && fsio::hash_file(existing.take(self.size + 1))? == found
        {
            return Ok((found, false));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        self.file.as_file().sync_all()?;
        self.file.persist(path).map_err(|e| e.error)?;
        Ok((found, true))
    }

    /// The number of bytes written so far.
    pub fn size(&self) -> u64 {
        self.size
    }
}

impl io::Write for BlobWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.too_large || buf.len() as u64 > MAX_BLOB_BYTES - self.size {
            self.too_large = true;
            return Err(io::Error::other(StoreError::TooLarge {
                limit: MAX_BLOB_BYTES,
            }));
        }
        let written = self.file.write(buf)?;
        self.hasher.update(&buf[..written]);
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
