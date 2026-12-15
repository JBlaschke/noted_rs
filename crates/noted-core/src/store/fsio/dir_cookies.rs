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
        let mut file = File::open(dir)?;
        let offsets = self
            .0
            .entry(dir.to_owned())
            .or_insert_with(|| offsets(&file));
        if let Some(offset) = offsets.get(name)
            && file.seek(SeekFrom::Start(*offset)).is_ok()
        {
            let mut buf = [MaybeUninit::uninit(); 512];
            if let Some(Ok(entry)) = RawDir::new(file, &mut buf).next()
                && entry.file_name().to_bytes() == name.as_bytes()
            {
                return Ok(true);
            }
        }
        // The directory may have changed, been replaced, or not support seeking. Neither
        // a missing hint nor an obsolete position tells us the name is absent.
        super::listed_name(dir, name)
    }
}

fn offsets(file: &File) -> HashMap<OsString, u64> {
    let mut hints = HashMap::new();
    let mut buf = [MaybeUninit::uninit(); 8192];
    let mut entries = RawDir::new(file, &mut buf);
    let mut offset = 0;
    while let Some(Ok(entry)) = entries.next() {
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        hints.insert(name.to_owned(), offset);
        offset = entry.next_entry_cookie();
    }
    hints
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
