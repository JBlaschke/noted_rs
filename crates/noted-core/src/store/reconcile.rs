//! The reconcile scan: hash docs on disk, refresh `.noted/index.json` and journal external edits.

use std::collections::BTreeMap;
use std::fs::{File, Metadata};
use std::io;
use std::path::Path;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::{ACTOR_FS, Change, Store, StoreError, fsio, journal::Journal};
use crate::hash::Hash;
use crate::path::{DocKind, DocPath};

/// The rebuildable record of the last scan in `.noted/index.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct ScanCache {
    /// The schema of this file: 1.
    pub schema: u32,
    /// Per doc what the last scan saw.
    pub files: BTreeMap<DocPath, FileStamp>,
}

/// What a scan saw of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileStamp {
    /// Size in bytes.
    pub size: u64,
    /// Modification time in nanoseconds since the Unix epoch.
    pub mtime_ns: i128,
    #[cfg(not(unix))]
    pub created_ns: Option<i128>,
    #[cfg(unix)]
    pub inode: u64,
    #[cfg(unix)]
    pub ctime: (i64, i64),
    /// The hash of the bytes at that time.
    pub hash: Hash,
}

fn timestamp(time: SystemTime) -> i128 {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    }
}

impl FileStamp {
    fn of(meta: &Metadata, hash: Hash) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            size: meta.len(),
            mtime_ns: timestamp(meta.modified()?),
            hash,
            #[cfg(not(unix))]
            created_ns: meta.created().ok().map(timestamp),
            #[cfg(unix)]
            inode: meta.ino(),
            #[cfg(unix)]
            ctime: (meta.ctime(), meta.ctime_nsec()),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    AllDocs,
    Items,
}

// Open each regular file using names enumerated in this pass. Never retain directory entries
// across calls, or recurse into device state, unrelated subtrees or links.
fn walk(
    root: &Path,
    relative: &str,
    scope: Scope,
    open: &mut impl FnMut(&Path) -> io::Result<Option<File>>,
    visit: &mut impl FnMut(DocPath, File) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let Some(entries) = fsio::read_dir_exact(root, Path::new(relative))? else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        // DocPath always uses '/', independently of the native path separator.
        let text = if relative.is_empty() {
            name.to_owned()
        } else {
            format!("{relative}/{name}")
        };
        if scope == Scope::Items && relative.is_empty() && text != "items" {
            continue;
        }
        if kind.is_file() {
            if let Ok(doc) = DocPath::parse(&text)
                && (scope == Scope::AllDocs || doc.kind() == DocKind::Item)
                && let Some(file) = open(Path::new(&text))?
            {
                visit(doc, file)?;
            }
        } else if kind.is_dir()
            && (matches!(text.as_str(), "items" | "workflows" | "blobs")
                || text.strip_prefix("blobs/").is_some_and(|s| {
                    s.len() == 2
                        && s.bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                }))
        {
            walk(root, &text, scope, open, visit)?;
        }
    }
    Ok(())
}

pub(super) fn visit_files(
    root: &Path,
    scope: Scope,
    mut visit: impl FnMut(DocPath, File) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    walk(root, "", scope, &mut fsio::bulk_opener(root), &mut visit)
}

/// Snapshot the disk state, retaining even unparseable or oversized documents in the feed.
pub(super) fn scan(store: &Store) -> Result<ScanCache, StoreError> {
    let path = fsio::file_path(store.dir(), Path::new(".noted/index.json"))?;
    let previous = fsio::optional(File::open(&path))?
        .and_then(|file| serde_json::from_reader::<_, ScanCache>(io::BufReader::new(file)).ok())
        .filter(|c| c.schema == 1);
    let mut cache = ScanCache {
        schema: 1,
        files: BTreeMap::new(),
    };
    visit_files(store.dir(), Scope::AllDocs, |doc, file| {
        let meta = file.metadata()?;
        // Even a subsecond mtime and ctime can survive an equal-length in-place edit.
        // The previous scan can spare an index rewrite, but cannot certify the live bytes.
        cache
            .files
            .insert(doc, FileStamp::of(&meta, fsio::hash_file(file)?)?);
        Ok(())
    })?;
    if previous.as_ref() != Some(&cache) {
        fsio::write_atomic(
            &path,
            &serde_json::to_vec(&cache).map_err(io::Error::other)?,
        )?;
    }
    Ok(cache)
}

pub(super) fn run(
    store: &Store,
    journal: &mut Journal,
    file: &mut File,
) -> Result<Vec<Change>, StoreError> {
    let cache = scan(store)?;
    let deleted = journal
        .latest
        .values()
        .filter(|c| c.hash.is_some() && !cache.files.contains_key(&c.path))
        .map(|c| (&c.path, None));
    let mut changes = Vec::new();
    let mut seq = journal.head;
    for (doc, hash) in cache
        .files
        .iter()
        .map(|(p, s)| (p, Some(s.hash)))
        .chain(deleted)
    {
        if let Some(change) = journal.observation_after(seq, doc, hash, ACTOR_FS)? {
            seq = change.seq;
            changes.push(change);
        }
    }
    drop(cache); // Release the scan before populating journal.latest on a large import.
    journal.append_group(file, &changes)?;
    Ok(changes)
}
