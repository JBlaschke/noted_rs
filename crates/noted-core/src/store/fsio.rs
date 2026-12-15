//! File primitives of the store: atomic replacement and the advisory lock (§4.1).

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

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

fn listed_name(dir: &Path, name: &OsStr) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        if entry?.file_name() == name {
            return Ok(true);
        }
    }
    Ok(false)
}

fn exact_name(dir: &Path, name: &OsStr, path: &Path, meta: &fs::Metadata) -> io::Result<bool> {
    #[cfg(target_os = "macos")]
    if !meta.is_symlink() {
        // Darwin realpath obtains ATTR_CMN_NAME for these filesystems. On other mounts it
        // may echo the lookup spelling, so use the directory entries there instead.
        let kind = rustix::fs::statfs(path)?.f_fstypename.map(|c| c as u8);
        if kind.starts_with(b"apfs\0") || kind.starts_with(b"hfs\0") {
            return Ok(optional(path.canonicalize())?.is_some_and(|p| p.file_name() == Some(name)));
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (path, meta);
    listed_name(dir, name)
}

/// Resolve a store-relative file, checking every existing component with lstat and its name
/// on disk. `None` means native lookup found a differently spelled entry.
/// `relative` comes only from internal constants or a validated DocPath.
fn checked_path(root: &Path, relative: &Path, directory: bool) -> io::Result<Option<PathBuf>> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(unexpected(root));
    }
    let mut path = root.to_owned();
    let mut components = relative.iter().peekable();
    while let Some(part) = components.next() {
        let next = path.join(part);
        if let Some(meta) = optional(fs::symlink_metadata(&next))? {
            if !exact_name(&path, part, &next, &meta)? {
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
    checked_path(root, relative, false)
}

/// Look up the exact live path, even when its name came from a buffered `read_dir` entry.
pub(super) fn open_exact(root: &Path, relative: &Path) -> io::Result<Option<File>> {
    match candidate(root, relative)? {
        Some(path) => optional(File::open(path)),
        None => Ok(None),
    }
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
    let dir = checked_path(root, relative, true)?.ok_or_else(alias)?;
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub(super) fn read_doc(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    optional(File::open(path))?.map(read_bytes).transpose()
}

pub(super) fn read_bytes(file: File) -> Result<Vec<u8>, StoreError> {
    let mut bytes = Vec::new();
    file.take(MAX_DOC_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DOC_BYTES {
        return Err(StoreError::TooLarge {
            limit: MAX_DOC_BYTES,
        });
    }
    Ok(bytes)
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
