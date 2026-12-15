//! Linux `getdents64` positions are lookup hints only. Seeking and reading a fresh entry
//! establishes the actual name, including in a casefolded directory.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Seek, SeekFrom};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rustix::fs::RawDir;

#[derive(Default)]
pub(super) struct DirectoryCookies(HashMap<PathBuf, HashMap<OsString, u64>>);

impl DirectoryCookies {
    pub(super) fn contains(&mut self, dir: &Path, name: &OsStr) -> io::Result<bool> {
        if let Some(&offset) = self.0.get(dir).and_then(|hints| hints.get(name))
            && matches_at(dir, offset, name)?
        {
            return Ok(true);
        }
        // Reopen by path: a replaced or reorganized directory may invalidate every hint.
        // Even a newly populated table only tells us where to make the live observation.
        let file = File::open(dir)?;
        #[cfg(test)]
        super::lookup_scans::record(dir);
        if let Ok(hints) = offsets(&file) {
            let offset = hints.get(name).copied();
            self.0.insert(dir.to_owned(), hints);
            if let Some(offset) = offset
                && matches_at(dir, offset, name)?
            {
                return Ok(true);
            }
        }
        super::listed_name(dir, name)
    }
}

fn matches_at(dir: &Path, offset: u64, name: &OsStr) -> io::Result<bool> {
    let mut file = File::open(dir)?;
    let mut buf = [MaybeUninit::uninit(); 512];
    Ok(file.seek(SeekFrom::Start(offset)).is_ok()
        && matches!(RawDir::new(file, &mut buf).next(), Some(Ok(entry)) if entry.file_name().to_bytes() == name.as_bytes()))
}

fn offsets(file: &File) -> io::Result<HashMap<OsString, u64>> {
    let mut hints = HashMap::new();
    let mut buf = [MaybeUninit::uninit(); 8192];
    let mut offset = 0;
    let mut entries = RawDir::new(file, &mut buf);
    while let Some(entry) = entries.next() {
        let entry = entry?;
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        hints.insert(name.to_owned(), offset);
        offset = entry.next_entry_cookie();
    }
    Ok(hints)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_replaced_directory_invalidates_both_hits_and_misses() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("items");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("first.md"), b"original").unwrap();
        let mut cookies = DirectoryCookies::default();
        assert!(cookies.contains(&dir, OsStr::new("first.md")).unwrap());
        assert!(!cookies.contains(&dir, OsStr::new("second.md")).unwrap());
        fs::rename(&dir, tmp.path().join("old")).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("First.MD"), b"alias").unwrap();
        fs::write(dir.join("second.md"), b"new").unwrap();
        assert!(!cookies.contains(&dir, OsStr::new("first.md")).unwrap());
        assert!(cookies.contains(&dir, OsStr::new("second.md")).unwrap());
    }
}
