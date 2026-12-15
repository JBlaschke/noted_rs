//! Fractional position keys that order siblings (D5, §5.1).

// Stub of WP-00: WP-10 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A sibling position: a non-empty string of `0-9 A-Z a-z`, ordered bytewise.
///
/// Serde reads and writes the string form.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PosKey(String);

/// A string that is not a position key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid position {0:?}: expected one or more of 0-9, A-Z, a-z")]
pub struct PosKeyError(pub String);

impl PosKey {
    /// Makes a key strictly between `a` and `b`; `None` stands for "no lower" or "no upper"
    /// bound.
    ///
    /// Requires `a < b` when both are given. The result is not empty and does not end in `0`;
    /// `between(None, None)` is `"U"`.
    pub fn between(a: Option<&PosKey>, b: Option<&PosKey>) -> PosKey {
        todo!()
    }

    /// The key as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PosKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for PosKey {
    type Err = PosKeyError;

    /// Accepts any non-empty string of the alphabet (also one that ends in `0`: reading is
    /// tolerant, D21).
    fn from_str(s: &str) -> Result<PosKey, PosKeyError> {
        todo!()
    }
}

impl TryFrom<String> for PosKey {
    type Error = PosKeyError;

    fn try_from(s: String) -> Result<PosKey, PosKeyError> {
        s.parse()
    }
}

impl From<PosKey> for String {
    fn from(key: PosKey) -> String {
        key.0
    }
}
