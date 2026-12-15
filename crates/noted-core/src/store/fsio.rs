//! File primitives of the store: atomic replacement and the advisory lock (§4.1).

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use crate::hash::{Hash, Hasher};
use crate::limits::MAX_DOC_BYTES;
use crate::store::StoreError;

#[cfg(target_os = "linux")]
mod dir_cookies;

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
    #[cfg(all(test, target_os = "linux"))]
    lookup_scans::record(dir);
    for entry in fs::read_dir(dir)? {
        if entry?.file_name() == name {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(all(test, target_os = "linux"))]
pub(super) mod lookup_scans {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    type Counts = BTreeMap<PathBuf, usize>;
    thread_local! { static COUNTS: RefCell<Option<Counts>> = const { RefCell::new(None) }; }

    pub(super) fn record(dir: &Path) {
        COUNTS.with_borrow_mut(|counts| {
            if let Some(counts) = counts {
                *counts.entry(dir.to_owned()).or_default() += 1;
            }
        });
    }

    pub(in crate::store) fn measure(f: impl FnOnce()) -> Counts {
        COUNTS.set(Some(Counts::new()));
        f();
        COUNTS.take().unwrap()
    }
}

#[cfg(target_os = "macos")]
fn native_spelling(root: &Path, path: &Path, meta: &fs::Metadata) -> io::Result<Option<bool>> {
    if meta.is_symlink() {
        return Ok(None);
    }
    // Darwin realpath obtains ATTR_CMN_NAME on APFS and HFS+. Other filesystems can echo
    // the input spelling, so fall back to directory entries there.
    let Some(stat) = optional(rustix::fs::statfs(path).map_err(Into::into))? else {
        return Ok(Some(false));
    };
    let kind = stat.f_fstypename.map(|c| c as u8);
    if !kind.starts_with(b"apfs\0") && !kind.starts_with(b"hfs\0") {
        return Ok(None);
    }
    let relative = path.strip_prefix(root).map_err(io::Error::other)?;
    Ok(Some(
        optional(path.canonicalize())?.is_some_and(|actual| actual.ends_with(relative)),
    ))
}

/// Resolve a store-relative file, checking every existing component with lstat and its name
/// on disk. `None` means native lookup found a differently spelled entry.
/// `relative` comes only from internal constants or a validated DocPath.
fn checked_path(
    root: &Path,
    relative: &Path,
    directory: bool,
    mut listed: impl FnMut(&Path, &OsStr) -> io::Result<bool>,
) -> io::Result<Option<PathBuf>> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(unexpected(root));
    }
    let mut path = root.to_owned();
    let mut components = relative.iter().peekable();
    while let Some(part) = components.next() {
        let next = path.join(part);
        if let Some(meta) = optional(fs::symlink_metadata(&next))? {
            #[cfg(target_os = "macos")]
            let exact = match native_spelling(root, &next, &meta)? {
                Some(exact) => exact,
                None => listed(&path, part)?,
            };
            #[cfg(not(target_os = "macos"))]
            let exact = listed(&path, part)?;
            if !exact {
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
    checked_path(root, relative, false, listed_name)
}

/// Look up the exact live path, even when its name came from a buffered `read_dir` entry.
pub(super) fn open_exact(root: &Path, relative: &Path) -> io::Result<Option<File>> {
    open_candidate(candidate(root, relative)?)
}

fn open_candidate(path: Option<PathBuf>) -> io::Result<Option<File>> {
    match path {
        Some(path) => optional(File::open(path)),
        None => Ok(None),
    }
}

/// Reuse Linux directory positions, never a previously observed spelling or file type.
#[derive(Default)]
pub(super) struct ExactNames {
    #[cfg(target_os = "linux")]
    cookies: Option<dir_cookies::DirectoryCookies>,
}

impl ExactNames {
    pub(super) fn for_bulk(bulk: bool) -> Self {
        #[cfg(not(target_os = "linux"))]
        let _ = bulk;
        Self {
            #[cfg(target_os = "linux")]
            cookies: bulk.then(dir_cookies::DirectoryCookies::default),
        }
    }

    pub(super) fn candidate(
        &mut self,
        root: &Path,
        relative: &Path,
    ) -> io::Result<Option<PathBuf>> {
        #[cfg(target_os = "linux")]
        if let Some(cookies) = &mut self.cookies {
            return checked_path(root, relative, false, |dir, name| {
                cookies.contains(dir, name)
            });
        }
        candidate(root, relative)
    }

    pub(super) fn file_path(&mut self, root: &Path, relative: &Path) -> io::Result<PathBuf> {
        self.candidate(root, relative)?.ok_or_else(alias)
    }

    pub(super) fn open(&mut self, root: &Path, relative: &Path) -> io::Result<Option<File>> {
        open_candidate(self.candidate(root, relative)?)
    }
}

pub(super) fn bulk_opener(root: &Path) -> impl FnMut(&Path) -> io::Result<Option<File>> {
    let mut names = ExactNames::for_bulk(true);
    move |relative| names.open(root, relative)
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
    let dir = dir_path(root, relative)?;
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub(super) fn dir_path(root: &Path, relative: &Path) -> io::Result<PathBuf> {
    checked_path(root, relative, true, listed_name)?.ok_or_else(alias)
}

pub(super) fn read_dir_exact(root: &Path, relative: &Path) -> io::Result<Option<fs::ReadDir>> {
    match checked_path(root, relative, true, listed_name)? {
        Some(path) => optional(fs::read_dir(path)),
        None => Ok(None),
    }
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
    /// Waits for an active writer without initializing a store's private files.
    pub(super) fn acquire_existing(store_dir: &Path) -> io::Result<Option<Lock>> {
        let path = file_path(store_dir, Path::new(".noted/lock"))?;
        let Some(file) = optional(File::open(path))? else {
            return Ok(None);
        };
        fs4::FileExt::lock_shared(&file)?;
        Ok(Some(Lock { _file: file }))
    }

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
