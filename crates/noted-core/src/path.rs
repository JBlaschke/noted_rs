//! Doc paths: the store-relative paths of the synced files (§4.1, §5.1).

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
        let err = |reason: &str| PathError {
            input: s.to_string(),
            reason: reason.to_string(),
        };
        if s.is_empty() {
            return Err(err("empty path"));
        }
        if !s.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(err("only visible ASCII characters are allowed"));
        }
        if s == "noted.toml" {
            return Ok(DocPath(s.to_string()));
        }
        if let Some(rest) = s.strip_prefix("workflows/") {
            let slug = rest
                .strip_suffix(".toml")
                .ok_or_else(|| err("a workflow path ends in .toml"))?;
            return if is_slug(slug) {
                Ok(DocPath(s.to_string()))
            } else {
                Err(err("not a valid workflow slug"))
            };
        }
        if let Some(rest) = s.strip_prefix("items/") {
            let id = rest
                .strip_suffix(".md")
                .or_else(|| rest.strip_suffix(".events.jsonl"))
                .ok_or_else(|| err("an item path ends in .md or .events.jsonl"))?;
            return if id.parse::<ItemId>().is_ok() {
                Ok(DocPath(s.to_string()))
            } else {
                Err(err("not a valid item id"))
            };
        }
        if let Some(rest) = s.strip_prefix("blobs/") {
            let (dir, file) = rest
                .split_once('/')
                .ok_or_else(|| err("a blob path is blobs/<aa>/<sha256>.json"))?;
            let hash = file
                .strip_suffix(".json")
                .ok_or_else(|| err("only blob descriptions (.json) are docs"))?;
            if hash.parse::<Hash>().is_err() {
                return Err(err("not a valid blob hash"));
            }
            if dir != &hash[..2] {
                return Err(err("the directory is not the first two digits of the hash"));
            }
            return Ok(DocPath(s.to_string()));
        }
        Err(err("not a synced path"))
    }

    /// The kind of doc at this path.
    pub fn kind(&self) -> DocKind {
        let s = self.0.as_str();
        if s == "noted.toml" {
            DocKind::Config
        } else if s.starts_with("workflows/") {
            DocKind::Workflow
        } else if s.starts_with("blobs/") {
            DocKind::BlobMeta
        } else if s.ends_with(".events.jsonl") {
            DocKind::Events
        } else {
            DocKind::Item
        }
    }

    /// `noted.toml`
    pub fn config() -> DocPath {
        DocPath("noted.toml".to_string())
    }

    /// `items/<id>.md`
    pub fn item(id: &ItemId) -> DocPath {
        DocPath(format!("items/{id}.md"))
    }

    /// `items/<id>.events.jsonl`
    pub fn events(id: &ItemId) -> DocPath {
        DocPath(format!("items/{id}.events.jsonl"))
    }

    /// `workflows/<slug>.toml`; fails when `slug` does not match §4.1.
    pub fn workflow(slug: &str) -> Result<DocPath, PathError> {
        if !is_slug(slug) {
            return Err(PathError {
                input: slug.to_string(),
                reason: "not a valid workflow slug".to_string(),
            });
        }
        Ok(DocPath(format!("workflows/{slug}.toml")))
    }

    /// `blobs/<aa>/<sha256>.json`
    pub fn blob_meta(h: &Hash) -> DocPath {
        let hex = h.to_string();
        DocPath(format!("blobs/{}/{hex}.json", &hex[..2]))
    }

    /// The path as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The item id of an `Item` or `Events` path.
    pub fn item_id(&self) -> Option<ItemId> {
        let rest = self.0.strip_prefix("items/")?;
        rest.split('.').next()?.parse().ok()
    }

    /// The slug of a `Workflow` path.
    pub fn workflow_slug(&self) -> Option<&str> {
        self.0.strip_prefix("workflows/")?.strip_suffix(".toml")
    }

    /// The blob hash of a `BlobMeta` path.
    pub fn blob_hash(&self) -> Option<Hash> {
        let rest = self.0.strip_prefix("blobs/")?;
        let (_, file) = rest.split_once('/')?;
        file.strip_suffix(".json")?.parse().ok()
    }
}

/// Whether `s` is a workflow slug: `^[a-z0-9]+(?:-[a-z0-9]+)*$`.
pub fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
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

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const ID: &str = "01JF3Z8K4T9XQ2M7N5P6R8S0VW";
    const HASH: &str = "9f2c1d0e8a7b6c5d4e3f2a1b0c9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a3b2c1d";

    #[test]
    fn accepts_the_five_shapes() {
        let good = [
            "noted.toml".to_string(),
            "workflows/simple.toml".to_string(),
            "workflows/new-user-account.toml".to_string(),
            "workflows/a1-b2-c3.toml".to_string(),
            "workflows/7.toml".to_string(),
            format!("items/{ID}.md"),
            format!("items/{ID}.events.jsonl"),
            format!("blobs/9f/{HASH}.json"),
        ];
        for g in &good {
            assert!(DocPath::parse(g).is_ok(), "{g}");
        }
    }

    #[test]
    fn rejects_everything_else() {
        let upper = HASH.to_uppercase();
        let lower_id = ID.to_lowercase();
        let cases: Vec<String> = vec![
            String::new(),
            "..".into(),
            "../noted.toml".into(),
            "items/../noted.toml".into(),
            format!("items/../items/{ID}.md"),
            format!("items/..%2F{ID}.md"),
            "/noted.toml".into(),
            format!("/items/{ID}.md"),
            "C:/noted.toml".into(),
            "items\\x.md".into(),
            format!("items\\{ID}.md"),
            "workflows\\simple.toml".into(),
            "./noted.toml".into(),
            format!("./items/{ID}.md"),
            "noted.toml/".into(),
            "noted.toml ".into(),
            " noted.toml".into(),
            "noted.toml\n".into(),
            "noted.toml\0".into(),
            "NOTED.TOML".into(),
            "noted.tom".into(),
            "other.toml".into(),
            "README.md".into(),
            ".gitignore".into(),
            ".noted/local.toml".into(),
            ".noted/changes.jsonl".into(),
            ".noted/sync/base/noted.toml".into(),
            format!(".noted/items/{ID}.md"),
            ".git/config".into(),
            "items".into(),
            "items/".into(),
            format!("items//{ID}.md"),
            format!("items/{ID}.md/"),
            format!("items/{ID}.MD"),
            format!("items/{ID}.md.md"),
            format!("items/{ID}.events.json"),
            format!("items/{ID}.events.jsonl.md"),
            format!("items/{lower_id}.md"),
            format!("items/{lower_id}.events.jsonl"),
            format!("items/{}.md", &ID[..25]),
            format!("items/{ID}X.md"),
            format!("items/8{}.md", &ID[1..]),
            format!("items/{ID}"),
            format!("items/sub/{ID}.md"),
            format!("items/{ID}\u{0}.md"),
            "items/.md".into(),
            "workflows/.toml".into(),
            "workflows/".into(),
            "workflows/simple".into(),
            "workflows/Simple.toml".into(),
            "workflows/-a.toml".into(),
            "workflows/a-.toml".into(),
            "workflows/a--b.toml".into(),
            "workflows/a_b.toml".into(),
            "workflows/a b.toml".into(),
            "workflows/sub/a.toml".into(),
            "workflows/a.toml/".into(),
            "workflows//a.toml".into(),
            "workflows/\u{430}.toml".into(),
            "workflows/caf\u{e9}.toml".into(),
            format!("blobs/9f/{HASH}"),
            format!("blobs/9f/{HASH}.JSON"),
            format!("blobs/9f/{HASH}.json/"),
            format!("blobs/9f/{HASH}.json.json"),
            format!("blobs/9f/{upper}.json"),
            format!("blobs/9F/{HASH}.json"),
            format!("blobs/ab/{HASH}.json"),
            format!("blobs/9/{HASH}.json"),
            format!("blobs/9f0/{HASH}.json"),
            format!("blobs/{HASH}.json"),
            format!("blobs//{HASH}.json"),
            format!("blobs/9f/{}.json", &HASH[..63]),
            format!("blobs/9f/{HASH}0.json"),
            format!("blobs/9f/sha256:{HASH}.json"),
            format!("blobs/9f/x/{HASH}.json"),
            format!("blobs/../9f/{HASH}.json"),
            "blobs/9f/.json".into(),
            "blobs/".into(),
            "blobs".into(),
            "blobs/9f".into(),
            "blobs/9f/".into(),
            "\u{ff4e}oted.toml".into(),
            "noted\u{2024}toml".into(),
        ];
        assert!(cases.len() >= 30);
        for c in &cases {
            let e = DocPath::parse(c).expect_err(c);
            assert_eq!(&e.input, c);
            assert!(!e.reason.is_empty());
        }
    }

    #[test]
    fn constructors_round_trip() {
        let id: ItemId = ID.parse().unwrap();
        let hash = Hash::of(b"abc");

        let p = DocPath::config();
        assert_eq!(DocPath::parse(p.as_str()).unwrap(), p);
        assert_eq!(p.kind(), DocKind::Config);
        assert_eq!(p.item_id(), None);
        assert_eq!(p.workflow_slug(), None);
        assert_eq!(p.blob_hash(), None);

        let p = DocPath::item(&id);
        assert_eq!(p.as_str(), format!("items/{ID}.md"));
        assert_eq!(DocPath::parse(p.as_str()).unwrap(), p);
        assert_eq!(p.kind(), DocKind::Item);
        assert_eq!(p.item_id(), Some(id));
        assert_eq!(p.workflow_slug(), None);
        assert_eq!(p.blob_hash(), None);

        let p = DocPath::events(&id);
        assert_eq!(p.as_str(), format!("items/{ID}.events.jsonl"));
        assert_eq!(DocPath::parse(p.as_str()).unwrap(), p);
        assert_eq!(p.kind(), DocKind::Events);
        assert_eq!(p.item_id(), Some(id));

        let p = DocPath::workflow("new-user-account").unwrap();
        assert_eq!(p.as_str(), "workflows/new-user-account.toml");
        assert_eq!(DocPath::parse(p.as_str()).unwrap(), p);
        assert_eq!(p.kind(), DocKind::Workflow);
        assert_eq!(p.workflow_slug(), Some("new-user-account"));
        assert_eq!(p.item_id(), None);
        assert!(DocPath::workflow("Bad Slug").is_err());
        assert!(DocPath::workflow("").is_err());
        assert!(DocPath::workflow("../x").is_err());

        let p = DocPath::blob_meta(&hash);
        let hex = hash.to_string();
        assert_eq!(p.as_str(), format!("blobs/{}/{hex}.json", &hex[..2]));
        assert_eq!(DocPath::parse(p.as_str()).unwrap(), p);
        assert_eq!(p.kind(), DocKind::BlobMeta);
        assert_eq!(p.blob_hash(), Some(hash));
        assert_eq!(p.item_id(), None);
    }

    #[test]
    fn slugs() {
        for good in ["a", "0", "a-b", "a1-2b-c", "simple"] {
            assert!(is_slug(good), "{good}");
        }
        for bad in [
            "", "-", "-a", "a-", "a--b", "A", "a_b", "a.b", "a b", "\u{e9}", "a\n",
        ] {
            assert!(!is_slug(bad), "{bad:?}");
        }
    }

    #[test]
    fn serde_round_trip_and_map_key() {
        let id: ItemId = ID.parse().unwrap();
        let p = DocPath::item(&id);
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(json, format!("\"items/{ID}.md\""));
        assert_eq!(serde_json::from_str::<DocPath>(&json).unwrap(), p);
        assert!(serde_json::from_str::<DocPath>("\"../x\"").is_err());

        let mut map = std::collections::BTreeMap::new();
        map.insert(DocPath::config(), 1);
        map.insert(p.clone(), 2);
        let json = serde_json::to_string(&map).unwrap();
        let back: std::collections::BTreeMap<DocPath, i32> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, map);
        assert!(
            serde_json::from_str::<std::collections::BTreeMap<DocPath, i32>>(r#"{"../x": 1}"#)
                .is_err()
        );
    }

    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else {
                out.push(path);
            }
        }
    }

    #[test]
    fn fixture_stores_parse() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let mut seen = 0;
        for store in ["store-basic", "store-damaged"] {
            let base = root.join(store);
            let mut files = Vec::new();
            walk(&base, &mut files);
            for f in files {
                let rel = f.strip_prefix(&base).unwrap();
                let rel = rel
                    .components()
                    .map(|c| c.as_os_str().to_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("/");
                let name = f.file_name().unwrap().to_str().unwrap();
                if matches!(name, "README.md" | ".gitignore" | ".gitattributes") {
                    continue;
                }
                // raw blob files: blobs/<aa>/<sha256> without an extension
                if rel.starts_with("blobs/") && !rel.ends_with(".json") {
                    continue;
                }
                DocPath::parse(&rel).unwrap_or_else(|e| panic!("{store}: {e}"));
                seen += 1;
            }
        }
        assert!(seen > 20, "only {seen} docs found");
    }

    proptest! {
        #[test]
        fn parse_never_panics(s in ".*") {
            let _ = DocPath::parse(&s);
        }

        #[test]
        fn accepted_paths_are_safe(s in "[a-zA-Z0-9./\\\\_-]{0,80}") {
            if let Ok(p) = DocPath::parse(&s) {
                prop_assert!(!s.contains(".."));
                prop_assert!(!s.contains('\\'));
                prop_assert!(!s.starts_with('/') && !s.ends_with('/'));
                prop_assert_eq!(p.as_str(), s.as_str());
            }
        }

        #[test]
        fn constructed_slug_paths_parse(slug in "[a-z0-9]{1,5}(-[a-z0-9]{1,5}){0,3}") {
            let p = DocPath::workflow(&slug).unwrap();
            let parsed = DocPath::parse(p.as_str()).unwrap();
            prop_assert_eq!(parsed.workflow_slug(), Some(slug.as_str()));
        }
    }
}
