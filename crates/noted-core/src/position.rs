//! Fractional position keys that order siblings (D5, §5.1).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE: usize = 62;
/// Index of `U`, the first key.
const MID: usize = 30;

fn digit_value(b: u8) -> usize {
    DIGITS.iter().position(|&d| d == b).unwrap_or(0)
}

/// A key strictly between `a` and `b` (`a` padded with `0`s, `None` = no upper bound), as
/// base-62 fractions. `None` when there is none. The result never ends in `0`.
fn midpoint(a: &[u8], b: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut upper = b;
    loop {
        let i = out.len();
        let lo = a.get(i).copied().unwrap_or(b'0');
        let db = if let Some(bound) = upper {
            let hi = *bound.get(i)?;
            if lo == hi {
                out.push(lo);
                continue;
            }
            digit_value(hi)
        } else {
            BASE
        };
        let da = digit_value(lo);
        if db <= da {
            return None;
        }
        if db - da > 1 {
            out.push(DIGITS[(da + db) / 2]);
            return Some(out);
        }
        if upper.is_some_and(|bound| i + 1 < bound.len()) {
            out.push(DIGITS[db]);
            return Some(out);
        }
        // Taking the lower of adjacent digits leaves the suffix unbounded above.
        out.push(lo);
        upper = None;
    }
}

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
    ///
    /// When the precondition is broken (`a >= b`), or when no key exists between the two (for
    /// example `"A"` and `"A0"`), nothing panics: the result is a valid key that is greater
    /// than `a` (`a` followed by `U`), or `"U"` when there is no `a`.
    pub fn between(a: Option<&PosKey>, b: Option<&PosKey>) -> PosKey {
        if a.is_none() && b.is_none() {
            return PosKey("U".to_string());
        }
        let lo = a.map_or("", PosKey::as_str).as_bytes();
        let hi = b.map(|k| k.as_str().as_bytes());
        let ordered = match (a, b) {
            (Some(a), Some(b)) => a < b,
            _ => true,
        };
        let found = if ordered { midpoint(lo, hi) } else { None };
        let bytes = found.unwrap_or_else(|| {
            let mut v = lo.to_vec();
            v.push(DIGITS[MID]);
            v
        });
        // Only ASCII digits of the alphabet are ever pushed.
        PosKey(bytes.into_iter().map(char::from).collect())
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
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(PosKeyError(s.to_string()));
        }
        Ok(PosKey(s.to_string()))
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

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn k(s: &str) -> PosKey {
        s.parse().unwrap()
    }

    fn check(a: Option<&PosKey>, b: Option<&PosKey>) -> PosKey {
        let m = PosKey::between(a, b);
        if let Some(a) = a {
            assert!(a < &m, "{a} < {m}");
        }
        if let Some(b) = b {
            assert!(&m < b, "{m} < {b}");
        }
        assert!(!m.as_str().is_empty());
        assert!(!m.as_str().ends_with('0'), "{m}");
        m
    }

    #[test]
    fn first_key() {
        assert_eq!(PosKey::between(None, None).as_str(), "U");
    }

    #[test]
    fn edge_cases() {
        for (a, b) in [
            (Some("A"), Some("A1")),
            (Some("A"), Some("A01")),
            (Some("A"), Some("A001")),
            (Some("A"), Some("B")),
            (Some("A9"), Some("B")),
            (Some("Az"), Some("B")),
            (Some("A0"), Some("A1")),
            (Some("A00"), Some("A01")),
            (Some("0"), Some("1")),
            (Some("0"), Some("01")),
            (Some("z"), None),
            (Some("zzz"), None),
            (None, Some("1")),
            (None, Some("01")),
            (None, Some("001")),
            (None, Some("0V")),
            (None, Some("A")),
            (Some("y"), Some("z")),
            (Some("yz"), Some("z")),
            (Some("U"), Some("V")),
            (Some("A"), None),
            (None, Some("zzzzz")),
        ] {
            let (a, b) = (a.map(k), b.map(k));
            check(a.as_ref(), b.as_ref());
        }
    }

    #[test]
    fn broken_precondition_does_not_panic() {
        for (a, b) in [
            ("B", "A"),
            ("A", "A"),
            ("A", "A0"),
            ("A0", "A00"),
            ("0", "0"),
            ("z", "0"),
        ] {
            let m = PosKey::between(Some(&k(a)), Some(&k(b)));
            assert!(!m.as_str().is_empty());
            assert!(!m.as_str().ends_with('0'));
        }
        let m = PosKey::between(None, Some(&k("0")));
        assert!(!m.as_str().is_empty());
        assert!(!m.as_str().ends_with('0'));
    }

    #[test]
    fn exact_midpoints() {
        for (lo, hi, expected) in [
            (None, None, "U"),
            (None, Some("001"), "000V"),
            (Some("zzz"), None, "zzzV"),
            (Some("Azzy"), Some("B"), "Azzz"),
            (Some("A"), Some("A0010"), "A001"),
            (Some("A1"), Some("A5"), "A3"),
            (None, Some("00"), "U"),
            (Some("A"), Some("A00"), "AU"),
            (Some("B"), Some("B"), "BU"),
            (Some("B"), Some("A"), "BU"),
        ] {
            let mid = PosKey::between(lo.map(k).as_ref(), hi.map(k).as_ref());
            assert_eq!(mid.as_str(), expected, "{lo:?}, {hi:?}");
        }
    }

    #[test]
    fn extend_and_split_long_key() {
        let prefix = "z".repeat(65536);
        let lower = k(&prefix);
        let upper = check(Some(&lower), None);
        assert_eq!(upper.as_str(), format!("{prefix}V"));
        let mid = check(Some(&lower), Some(&upper));
        assert_eq!(mid.as_str(), format!("{prefix}F"));
    }

    #[test]
    fn growth_is_slow() {
        let mut last = check(None, None);
        for _ in 0..200 {
            last = check(Some(&last), None);
        }
        assert!(last.as_str().len() < 64, "back {last}");

        let mut first = PosKey::between(None, None);
        for _ in 0..200 {
            first = check(None, Some(&first));
        }
        assert!(first.as_str().len() < 64, "front {first}");

        let lo = k("A");
        let mut hi = k("B");
        for _ in 0..200 {
            hi = check(Some(&lo), Some(&hi));
        }
        assert!(hi.as_str().len() < 64, "between, near lower {hi}");

        let mut lo = k("A");
        let hi = k("B");
        for _ in 0..200 {
            lo = check(Some(&lo), Some(&hi));
        }
        assert!(lo.as_str().len() < 64, "between, near upper {lo}");
    }

    #[test]
    fn parse_rules() {
        assert!("U".parse::<PosKey>().is_ok());
        assert!("A0".parse::<PosKey>().is_ok());
        assert!("0".parse::<PosKey>().is_ok());
        assert!(
            "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
                .parse::<PosKey>()
                .is_ok()
        );
        for bad in [
            "", " ", "a b", "a-b", "a_b", "\u{e9}", "a\n", "a\u{0}", "\u{ff11}",
        ] {
            assert!(bad.parse::<PosKey>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn serde_round_trip() {
        let key = k("A0z");
        let json = serde_json::to_string(&key).unwrap();
        assert_eq!(json, "\"A0z\"");
        assert_eq!(serde_json::from_str::<PosKey>(&json).unwrap(), key);
        assert!(serde_json::from_str::<PosKey>("\"\"").is_err());
        assert!(serde_json::from_str::<PosKey>("\"a-b\"").is_err());
    }

    #[test]
    fn order_is_byte_order() {
        assert!(k("9") < k("A"));
        assert!(k("Z") < k("a"));
        assert!(k("A") < k("A0"));
    }

    #[derive(Debug, Clone)]
    enum Op {
        Front,
        Back,
        Between(usize),
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            Just(Op::Front),
            Just(Op::Back),
            (0usize..1000).prop_map(Op::Between),
        ]
    }

    proptest! {
        #[test]
        fn random_insertions_stay_ordered(ops in proptest::collection::vec(op(), 1000)) {
            let mut keys: Vec<PosKey> = vec![PosKey::between(None, None)];
            for op in ops {
                match op {
                    Op::Front => {
                        let m = PosKey::between(None, keys.first());
                        keys.insert(0, m);
                    }
                    Op::Back => {
                        let m = PosKey::between(keys.last(), None);
                        keys.push(m);
                    }
                    Op::Between(i) => {
                        let i = i % keys.len();
                        let m = PosKey::between(Some(&keys[i]), keys.get(i + 1));
                        keys.insert(i + 1, m);
                    }
                }
            }
            for w in keys.windows(2) {
                prop_assert!(w[0] < w[1], "{} < {}", w[0], w[1]);
            }
            for key in &keys {
                prop_assert!(!key.as_str().ends_with('0'));
                prop_assert!(!key.as_str().is_empty());
            }
        }

        #[test]
        fn hand_written_neighbours(a in "[0-9A-Za-z]{1,6}", b in "[0-9A-Za-z]{1,6}") {
            let (a, b) = (k(&a), k(&b));
            let m = PosKey::between(Some(&a), Some(&b));
            prop_assert!(!m.as_str().is_empty());
            prop_assert!(!m.as_str().ends_with('0'));
            if a < b && (a.as_str().to_string() + "0" != b.as_str()) {
                // a key exists unless b is a followed by a single `0` or only zeros
                let only_zeros = b.as_str().starts_with(a.as_str())
                    && b.as_str()[a.as_str().len()..].bytes().all(|c| c == b'0');
                if !only_zeros {
                    prop_assert!(a < m && m < b, "{a} < {m} < {b}");
                }
            }
            let up = PosKey::between(Some(&a), None);
            prop_assert!(a < up && !up.as_str().ends_with('0'));
            let down = PosKey::between(None, Some(&b));
            let only_zeros = b.as_str().bytes().all(|c| c == b'0');
            prop_assert!(!down.as_str().ends_with('0'));
            if !only_zeros {
                prop_assert!(down < b, "{down} < {b}");
            }
        }

        #[test]
        fn parse_never_panics(s in ".*") {
            let _ = s.parse::<PosKey>();
        }
    }
}
