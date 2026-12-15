//! Doc paths: the store-relative paths of the synced files (§4.1, §5.1).

// Stub of WP-00: WP-10 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::hash::Hash;
use crate::id::ItemId;

/// The path of a doc relative to the store, `/`-separated and validated against §4.1.
///
/// Serde reads and writes the string form, so a `DocPath` also works as a JSON map key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DocPath(String);

/// What a doc holds; decides how it is validated and merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocKind {
    /// `noted.toml`
    Config,
    /// `workflows/<slug>.toml`
    Workflow,
    /// `items/<ULID>.md`
    Item,
    /// `items/<ULID>.events.jsonl`
    Events,
    /// `blobs/<aa>/<sha256>.json`
    BlobMeta,
}

/// A string that is not a doc path or not a workflow slug.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid path {input:?}: {reason}")]
pub struct PathError {
    /// The rejected text.
    pub input: String,
    /// Why it was rejected.
    pub reason: String,
}

impl DocPath {
    /// Accepts exactly the synced shapes of §4.1 and nothing else.
    pub fn parse(s: &str) -> Result<DocPath, PathError> {
        todo!()
    }

    /// The kind of doc at this path.
    pub fn kind(&self) -> DocKind {
        todo!()
    }

    /// `noted.toml`
    pub fn config() -> DocPath {
        todo!()
    }

    /// `items/<id>.md`
    pub fn item(id: &ItemId) -> DocPath {
        todo!()
    }

    /// `items/<id>.events.jsonl`
    pub fn events(id: &ItemId) -> DocPath {
        todo!()
    }

    /// `workflows/<slug>.toml`; fails when `slug` does not match §4.1.
    pub fn workflow(slug: &str) -> Result<DocPath, PathError> {
        todo!()
    }

    /// `blobs/<aa>/<sha256>.json`
    pub fn blob_meta(h: &Hash) -> DocPath {
        todo!()
    }

    /// The path as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The item id of an `Item` or `Events` path.
    pub fn item_id(&self) -> Option<ItemId> {
        todo!()
    }

    /// The slug of a `Workflow` path.
    pub fn workflow_slug(&self) -> Option<&str> {
        todo!()
    }

    /// The blob hash of a `BlobMeta` path.
    pub fn blob_hash(&self) -> Option<Hash> {
        todo!()
    }
}

/// Whether `s` is a workflow slug: `^[a-z0-9]+(?:-[a-z0-9]+)*$`.
pub fn is_slug(s: &str) -> bool {
    todo!()
}

impl fmt::Display for DocPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for DocPath {
    type Err = PathError;

    fn from_str(s: &str) -> Result<DocPath, PathError> {
        DocPath::parse(s)
    }
}

impl TryFrom<String> for DocPath {
    type Error = PathError;

    fn try_from(s: String) -> Result<DocPath, PathError> {
        DocPath::parse(&s)
    }
}

impl From<DocPath> for String {
    fn from(path: DocPath) -> String {
        path.0
    }
}
