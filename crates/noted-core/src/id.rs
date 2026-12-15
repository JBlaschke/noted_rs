//! Item ids (ULIDs) and the short ids of stages and resources (§5.1).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

const CROCKFORD: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const SHORT_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";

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
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        ItemId::from_parts(now, rand::random::<u128>())
    }

    /// Makes the id with the given time (milliseconds since the Unix epoch) and random part.
    pub fn from_parts(timestamp_ms: u64, random: u128) -> ItemId {
        ItemId(ulid::Ulid::from_parts(timestamp_ms, random))
    }

    /// The time part of the id, in milliseconds since the Unix epoch.
    pub fn timestamp_ms(&self) -> u64 {
        self.0.timestamp_ms()
    }
}

impl fmt::Display for ItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_string())
    }
}

impl FromStr for ItemId {
    type Err = IdError;

    /// Accepts exactly the form that `Display` writes (26 characters, upper case).
    fn from_str(s: &str) -> Result<ItemId, IdError> {
        let bytes = s.as_bytes();
        let valid =
            bytes.len() == 26 && bytes[0] <= b'7' && bytes.iter().all(|b| CROCKFORD.contains(b));
        if !valid {
            return Err(IdError(s.to_string()));
        }
        ulid::Ulid::from_string(s)
            .map(ItemId)
            .map_err(|_| IdError(s.to_string()))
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
    (0..crate::limits::SHORT_ID_LEN)
        .map(|_| SHORT_ALPHABET[rand::random_range(0..SHORT_ALPHABET.len())] as char)
        .collect()
}

/// Whether `s` has the form of a short id (6 characters of `[a-z0-9]`).
pub fn is_short_id(s: &str) -> bool {
    s.len() == crate::limits::SHORT_ID_LEN && s.bytes().all(|b| SHORT_ALPHABET.contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn display_parse_round_trip() {
        let id = ItemId::from_parts(1_700_000_000_000, 12345);
        let text = id.to_string();
        assert_eq!(text.len(), 26);
        assert_eq!(text.parse::<ItemId>().unwrap(), id);
        assert_eq!(id.timestamp_ms(), 1_700_000_000_000);
    }

    #[test]
    fn generate_is_fresh_and_recent() {
        let a = ItemId::generate();
        let b = ItemId::generate();
        assert_ne!(a, b);
        assert!(a.timestamp_ms() > 1_700_000_000_000);
    }

    #[test]
    fn rejects_bad_text() {
        let good = "01JF3Z8K4T9XQ2M7N5P6R8S0VW";
        assert!(good.parse::<ItemId>().is_ok());
        for bad in [
            "",
            "01JF3Z8K4T9XQ2M7N5P6R8S0V",
            "01JF3Z8K4T9XQ2M7N5P6R8S0VWX",
            "01jf3z8k4t9xq2m7n5p6r8s0vw",
            "01JF3Z8K4T9XQ2M7N5P6R8S0VI",
            "01JF3Z8K4T9XQ2M7N5P6R8S0VL",
            "01JF3Z8K4T9XQ2M7N5P6R8S0VO",
            "01JF3Z8K4T9XQ2M7N5P6R8S0VU",
            "81JF3Z8K4T9XQ2M7N5P6R8S0VW",
            "ZZZZZZZZZZZZZZZZZZZZZZZZZZ",
            " 1JF3Z8K4T9XQ2M7N5P6R8S0VW",
            "01JF3Z8K4T9XQ2M7N5P6R8S0V\u{0}",
            "01JF3Z8K4T9XQ2M7N5P6R8S0V\u{e9}",
        ] {
            assert!(bad.parse::<ItemId>().is_err(), "{bad:?}");
        }
        assert!("7ZZZZZZZZZZZZZZZZZZZZZZZZZ".parse::<ItemId>().is_ok());
    }

    #[test]
    fn serde_round_trip() {
        let id = ItemId::from_parts(1_700_000_000_000, 99);
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{id}\""));
        assert_eq!(serde_json::from_str::<ItemId>(&json).unwrap(), id);
        assert!(serde_json::from_str::<ItemId>("\"nope\"").is_err());
    }

    #[test]
    fn ordering_is_creation_order() {
        let a = ItemId::from_parts(1000, 5);
        let b = ItemId::from_parts(2000, 1);
        assert!(a < b);
        assert!(a.to_string() < b.to_string());
    }

    #[test]
    fn short_ids() {
        for _ in 0..100 {
            assert!(is_short_id(&short_id()));
        }
        for bad in [
            "",
            "abcde",
            "abcdefg",
            "ABCDEF",
            "abc-ef",
            "abcde\u{e9}",
            "abc de",
        ] {
            assert!(!is_short_id(bad), "{bad:?}");
        }
        assert!(is_short_id("k3f9qz"));
    }

    proptest! {
        #[test]
        fn parts_round_trip(ts in 0u64..(1u64 << 48), rnd in any::<u128>()) {
            let id = ItemId::from_parts(ts, rnd);
            prop_assert_eq!(id.timestamp_ms(), ts);
            prop_assert_eq!(id.to_string().parse::<ItemId>().unwrap(), id);
        }

        #[test]
        fn parse_never_panics(s in ".*") {
            let _ = s.parse::<ItemId>();
        }
    }
}
