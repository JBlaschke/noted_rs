//! Item ids (ULIDs) and the short ids of stages and resources (§5.1).

// Stub of WP-00: WP-10 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// The id of an item: a ULID, written as 26 characters of Crockford base32 in upper case.
///
/// `Ord` is the creation order. Serde reads and writes the string form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ItemId(ulid::Ulid);

/// A string that is not a ULID in the form of §4.1.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid id {0:?}: expected 26 characters of Crockford base32 in upper case")]
pub struct IdError(pub String);

impl ItemId {
    /// Makes a new id from the current time and fresh random bits.
    pub fn generate() -> ItemId {
        todo!()
    }

    /// Makes the id with the given time (milliseconds since the Unix epoch) and random part.
    pub fn from_parts(timestamp_ms: u64, random: u128) -> ItemId {
        todo!()
    }

    /// The time part of the id, in milliseconds since the Unix epoch.
    pub fn timestamp_ms(&self) -> u64 {
        todo!()
    }
}

impl fmt::Display for ItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

impl FromStr for ItemId {
    type Err = IdError;

    /// Accepts exactly the form that `Display` writes (26 characters, upper case).
    fn from_str(s: &str) -> Result<ItemId, IdError> {
        todo!()
    }
}

impl TryFrom<String> for ItemId {
    type Error = IdError;

    fn try_from(s: String) -> Result<ItemId, IdError> {
        s.parse()
    }
}

impl From<ItemId> for String {
    fn from(id: ItemId) -> String {
        id.to_string()
    }
}

/// Makes a random short id: 6 characters of `[a-z0-9]`, for stages and resources.
pub fn short_id() -> String {
    todo!()
}

/// Whether `s` has the form of a short id (6 characters of `[a-z0-9]`).
pub fn is_short_id(s: &str) -> bool {
    todo!()
}
