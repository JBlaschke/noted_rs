//! Items: the model of one `items/<ULID>.md` file, its validation and normalization (§4.2, §5.2).

// Stub of WP-00: WP-11 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::hash::Hash;
use crate::id::ItemId;
use crate::position::PosKey;
use crate::todo::Todo;

/// What an item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A note.
    #[default]
    Note,
    /// A todo: it has the `[todo]` table.
    Todo,
}

/// One item: the front matter and the Markdown body.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Equals the file name. Never changes.
    pub id: ItemId,
    /// Note or todo.
    pub kind: Kind,
    /// One line, 1 to 200 characters.
    pub title: String,
    /// The parent item; `None` for a root item.
    pub parent: Option<ItemId>,
    /// Order among the siblings.
    pub position: PosKey,
    /// Written sorted and without duplicates.
    pub tags: Vec<String>,
    /// Creation time, UTC, whole seconds.
    pub created: jiff::Timestamp,
    /// Time of the last change, UTC, whole seconds.
    pub updated: jiff::Timestamp,
    /// Present exactly when `kind` is `Todo`.
    pub todo: Option<Todo>,
    /// External resources.
    pub resources: Vec<Resource>,
    /// Unknown top-level keys, kept as they are.
    pub extra: toml::Table,
    /// The Markdown body, byte for byte, without the empty line that follows the front matter.
    pub body: String,
}

/// One `[[resources]]` entry: an external link and, optionally, its archived copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Resource {
    /// Short id (6 characters of `[a-z0-9]`), unique in the item.
    pub id: String,
    /// Absolute `http` or `https` URL.
    pub url: String,
    /// Optional title.
    pub title: Option<String>,
    /// Optional one-line note.
    pub note: Option<String>,
    /// The blob that holds the archived copy; written as `sha256:<64 hex>`.
    pub archive: Option<Hash>,
    /// When the copy was archived.
    pub archived_at: Option<jiff::Timestamp>,
    /// Unknown keys of this `[[resources]]` table, kept as they are.
    pub extra: toml::Table,
}

/// A rule of §4.2 that an item breaks; what `noted doctor` reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// The key the problem is in, for example `title` or `todo.stages[1].id`.
    pub key: String,
    /// What is wrong, as a sentence without a full stop.
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.key, self.message)
    }
}

/// Why bytes could not be read as an item, a workflow or a config file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FormatError {
    /// The bytes are not UTF-8.
    #[error("not UTF-8 text")]
    NotUtf8,
    /// An item file that does not start with a `+++` line.
    #[error("no front matter: the file does not start with a +++ line")]
    NoFrontMatter,
    /// An item file whose front matter has no closing `+++` line.
    #[error("the front matter has no closing +++ line")]
    Unterminated,
    /// The TOML does not parse. `line` is 1-based and counts from the start of the file.
    #[error("invalid TOML{}: {message}", .line.map(|l| format!(" in line {l}")).unwrap_or_default())]
    Toml {
        /// The parser's message.
        message: String,
        /// The line of the error, when known.
        line: Option<usize>,
    },
    /// A required key is missing, has the wrong type or, in files that reject unknown keys,
    /// is not known.
    #[error("{key}: {reason}")]
    Field {
        /// The key, for example `todo.stages[0].status`.
        key: String,
        /// What is wrong with it.
        reason: String,
    },
}

impl Item {
    /// Reads an item file. Tolerant (D21): fails only when the file cannot be understood at
    /// all; broken rules of §4.2 are reported by [`Item::validate`].
    pub fn parse(bytes: &[u8]) -> Result<Item, FormatError> {
        todo!()
    }

    /// Writes the canonical form of §4.2. `Item::parse(&x.to_bytes()) == Ok(x)`.
    pub fn to_bytes(&self) -> Vec<u8> {
        todo!()
    }

    /// Makes the item fit to be written: sorts the tags and removes duplicates, derives
    /// `todo.state` (§4.3).
    pub fn normalize(&mut self) {
        todo!()
    }

    /// Every rule of the §4.2 table that this item breaks; empty for a valid item.
    pub fn validate(&self) -> Vec<Problem> {
        todo!()
    }

    /// The resource with the given id.
    pub fn resource(&self, id: &str) -> Option<&Resource> {
        todo!()
    }
}

/// Whether `s` is a valid tag: `^[a-z0-9][a-z0-9_-]{0,31}$`.
pub fn is_tag(s: &str) -> bool {
    todo!()
}
