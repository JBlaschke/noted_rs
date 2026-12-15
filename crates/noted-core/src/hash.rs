//! SHA-256 hashes, the version of a doc and the name of a blob (D9, §5.1).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::Digest;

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
        let mut hasher = Hasher::new();
        hasher.update(bytes);
        hasher.finish()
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
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for Hash {
    type Err = HashError;

    /// Accepts exactly 64 lower-case hex digits.
    fn from_str(s: &str) -> Result<Hash, HashError> {
        fn nibble(b: u8) -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                _ => None,
            }
        }
        let text = s.as_bytes();
        if text.len() != 64 {
            return Err(HashError(s.to_string()));
        }
        let mut out = [0u8; 32];
        for (slot, pair) in out.iter_mut().zip(text.as_chunks::<2>().0.iter()) {
            match (nibble(pair[0]), nibble(pair[1])) {
                (Some(hi), Some(lo)) => *slot = hi << 4 | lo,
                _ => return Err(HashError(s.to_string())),
            }
        }
        Ok(Hash(out))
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
        Digest::update(&mut self.0, bytes);
    }

    /// Ends the hash.
    pub fn finish(self) -> Hash {
        Hash(self.0.finalize().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn known_vectors() {
        assert_eq!(Hash::of(b"").to_string(), EMPTY);
        assert_eq!(Hash::of(b"abc").to_string(), ABC);
    }

    #[test]
    fn hasher_in_pieces() {
        let mut h = Hasher::new();
        h.update(b"a");
        h.update(b"");
        h.update(b"bc");
        assert_eq!(h.finish(), Hash::of(b"abc"));
    }

    #[test]
    fn parse_and_display() {
        let h: Hash = ABC.parse().unwrap();
        assert_eq!(h.to_string(), ABC);
        assert_eq!(h, Hash::of(b"abc"));
        assert_eq!(Hash::from_bytes(*h.as_bytes()), h);
    }

    #[test]
    fn rejects_bad_text() {
        let upper = ABC.to_uppercase();
        let short = &ABC[..63];
        let long = format!("{ABC}0");
        let non_hex = format!("g{}", &ABC[1..]);
        let sha = format!("sha256:{ABC}");
        let spaced = format!(" {}", &ABC[1..]);
        let multi = format!("{}\u{e9}", &ABC[..62]);
        for bad in ["", &upper, short, &long, &non_hex, &sha, &spaced, &multi] {
            assert!(bad.parse::<Hash>().is_err(), "{bad:?}");
        }
        assert!(format!("A{}", &ABC[1..]).parse::<Hash>().is_err());
    }

    #[test]
    fn serde_round_trip() {
        let h = Hash::of(b"abc");
        let json = serde_json::to_string(&h).unwrap();
        assert_eq!(json, format!("\"{ABC}\""));
        assert_eq!(serde_json::from_str::<Hash>(&json).unwrap(), h);
        assert!(serde_json::from_str::<Hash>("\"abc\"").is_err());
    }

    proptest! {
        #[test]
        fn round_trip(bytes in any::<[u8; 32]>()) {
            let h = Hash::from_bytes(bytes);
            prop_assert_eq!(h.to_string().parse::<Hash>().unwrap(), h);
        }

        #[test]
        fn parse_never_panics(s in ".*") {
            let _ = s.parse::<Hash>();
        }

        #[test]
        fn chunked_equals_whole(data in proptest::collection::vec(any::<u8>(), 0..300), cut in 0usize..300) {
            let cut = cut.min(data.len());
            let mut h = Hasher::new();
            h.update(&data[..cut]);
            h.update(&data[cut..]);
            prop_assert_eq!(h.finish(), Hash::of(&data));
        }
    }
}
