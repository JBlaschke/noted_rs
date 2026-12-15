//! SHA-256 hashes, the version of a doc and the name of a blob (D9, §5.1).

// Stub of WP-00: WP-10 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A SHA-256 value, written as 64 lower-case hex digits.
///
/// Serde reads and writes the string form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hash([u8; 32]);

/// A string that is not 64 lower-case hex digits.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid hash {0:?}: expected 64 lower-case hex digits")]
pub struct HashError(pub String);

impl Hash {
    /// The SHA-256 of `bytes`.
    pub fn of(bytes: &[u8]) -> Hash {
        todo!()
    }

    /// Wraps an already computed SHA-256 value.
    pub fn from_bytes(bytes: [u8; 32]) -> Hash {
        Hash(bytes)
    }

    /// The 32 raw bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

impl FromStr for Hash {
    type Err = HashError;

    /// Accepts exactly 64 lower-case hex digits.
    fn from_str(s: &str) -> Result<Hash, HashError> {
        todo!()
    }
}

impl TryFrom<String> for Hash {
    type Error = HashError;

    fn try_from(s: String) -> Result<Hash, HashError> {
        s.parse()
    }
}

impl From<Hash> for String {
    fn from(hash: Hash) -> String {
        hash.to_string()
    }
}

/// Computes a [`struct@Hash`] from bytes that arrive in pieces (blob uploads and downloads).
#[derive(Debug, Clone, Default)]
pub struct Hasher(sha2::Sha256);

impl Hasher {
    /// Starts a new hash.
    pub fn new() -> Hasher {
        Hasher::default()
    }

    /// Adds bytes.
    pub fn update(&mut self, bytes: &[u8]) {
        todo!()
    }

    /// Ends the hash.
    pub fn finish(self) -> Hash {
        todo!()
    }
}
