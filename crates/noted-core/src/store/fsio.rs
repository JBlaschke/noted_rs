//! File primitives of the store: atomic replacement and the advisory lock (§4.1).

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::hash::{Hash, Hasher};
use crate::limits::MAX_DOC_BYTES;
use crate::store::StoreError;

pub(super) fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn unexpected(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("unexpected file type at {}", path.display()),
    )
}

#[derive(Debug, PartialEq, Eq)]
struct DirectoryStamp {
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl DirectoryStamp {
    fn read(path: &Path) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        let m = fs::symlink_metadata(path)?;
        Ok(Self {
            modified: m.modified()?,
            #[cfg(unix)]
            identity: (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()),
        })
    }
}

/// Reuse the listing across bulk reads; mutations check the actual names afresh.
#[derive(Debug, Default)]
pub(super) struct DirectoryNames(HashMap<PathBuf, (DirectoryStamp, HashSet<OsString>)>);

impl DirectoryNames {
    pub fn file(&mut self, root: &Path, relative: &Path) -> io::Result<Option<PathBuf>> {
        checked_path(root, relative, false, |dir, name| {
            let stamp = DirectoryStamp::read(dir)?;
            if let Some((old, names)) = self.0.get(dir)
                && *old == stamp
            {
                return Ok(names.contains(name));
            }
            let names = fs::read_dir(dir)?
                .map(|e| Ok(e?.file_name()))
                .collect::<io::Result<HashSet<_>>>()?;
            let exact = names.contains(name);
            self.0.insert(dir.into(), (stamp, names));
            Ok(exact)
        })
    }
}

fn exact_name(dir: &Path, name: &OsStr) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        if entry?.file_name() == name {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Resolve a store-relative file, checking every existing component with lstat and its name
/// as enumerated in the parent. `None` means native lookup found a differently spelled entry.
/// `relative` comes only from internal constants or a validated DocPath.
fn checked_path(
    root: &Path,
    relative: &Path,
    directory: bool,
    mut exact: impl FnMut(&Path, &OsStr) -> io::Result<bool>,
) -> io::Result<Option<PathBuf>> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(unexpected(root));
    }
    let mut path = root.to_owned();
    let mut components = relative.iter().peekable();
    while let Some(part) = components.next() {
        let next = path.join(part);
        if let Some(meta) = optional(fs::symlink_metadata(&next))? {
            if !exact(&path, part)? {
                return Ok(None);
            }
            let valid = if directory || components.peek().is_some() {
                meta.is_dir()
            } else {
                meta.is_file()
            };
            if !valid {
                return Err(unexpected(&next));
            }
        }
        path = next;
    }
    Ok(Some(path))
}

pub(super) fn candidate(root: &Path, relative: &Path) -> io::Result<Option<PathBuf>> {
    checked_path(root, relative, false, exact_name)
}

fn alias() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "a differently spelled entry occupies this path",
    )
}

pub(super) fn file_path(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    candidate(root, relative)?.ok_or_else(alias)
}

pub(super) fn create_dir(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    let dir = checked_path(root, relative, true, exact_name)?.ok_or_else(alias)?;
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub(super) fn read_doc(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    let Some(file) = optional(File::open(path))? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(MAX_DOC_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DOC_BYTES {
        return Err(StoreError::TooLarge {
            limit: MAX_DOC_BYTES,
        });
    }
    Ok(Some(bytes))
}

pub(super) fn hash_file(file: impl Read) -> io::Result<Hash> {
    let mut reader = BufReader::new(file);
    let mut hasher = Hasher::new();
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(hasher.finish());
        }
        hasher.update(buf);
        let len = buf.len();
        reader.consume(len);
    }
}

/// Replaces `path` atomically: writes a temporary file in the same directory, flushes it and
/// renames it over `path`. Creates missing parent directories.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

/// The advisory lock on `.noted/lock`, held for one write. Released when dropped.
#[derive(Debug)]
pub(crate) struct Lock {
    _file: File,
}

impl Lock {
    /// Takes the lock of the store in `store_dir`, waiting for other processes.
    pub(crate) fn acquire(store_dir: &Path) -> io::Result<Lock> {
        let path = file_path(store_dir, Path::new(".noted/lock"))?;
        fs::create_dir_all(store_dir.join(crate::config::STATE_DIR))?;
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        fs4::FileExt::lock(&file)?;
        Ok(Lock { _file: file })
    }
}
