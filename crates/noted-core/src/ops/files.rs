//! File resources: the names and media types of §4.6, and the ops that store a file and
//! attach it to an item (§5.4 "Resources (v1.3)").

use super::*;
use crate::limits::{
    FILE_HEAD_BYTES, MAX_BLOB_BYTES, MAX_FILE_EXT_BYTES, MAX_FILE_NAME_BYTES, MAX_TITLE_CHARS,
};
use crate::store::{BlobMeta, BlobWriter};
use std::io::{Read, Write};
use std::path::Path;

const ACTOR: &str = "file";
const PIECE: usize = 64 << 10;
const OCTET_STREAM: &str = "application/octet-stream";

/// A file that is in the store as a blob with its description, ready to attach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFile {
    /// The hash of the bytes.
    pub blob: Hash,
    /// The number of bytes.
    pub size: u64,
    /// The media type of the stored description.
    pub media_type: String,
    /// This upload's cleaned name (the stored description may be the first upload's).
    pub file_name: String,
}

fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200E}'
            | '\u{200F}'
            | '\u{061C}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200B}'..='\u{200D}'
            | '\u{2060}'
            | '\u{FEFF}'
    )
}

/// Makes a name that a browser or a path gave fit to show and to offer for a download: the part
/// after the last `/` or `\`, without control and invisible characters, with white space
/// collapsed, at most `MAX_FILE_NAME_BYTES` long, and `file` when nothing is left (§4.6).
pub fn clean_file_name(raw: &str) -> String {
    let name = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut out = String::with_capacity(name.len());
    let mut space = false;
    for c in name.chars() {
        if matches!(
            c,
            ' ' | '\t' | '\n' | '\u{B}' | '\u{C}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            space = true;
        } else if !c.is_control() && !is_invisible(c) {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    let out = out.trim_matches([' ', '.']);
    if out.is_empty() {
        return "file".into();
    }
    if out.len() <= MAX_FILE_NAME_BYTES {
        return out.into();
    }
    let (stem, suffix) = match out.rfind('.') {
        Some(i) if out.len() - i - 1 <= MAX_FILE_EXT_BYTES => out.split_at(i),
        _ => (out, ""),
    };
    let mut end = (MAX_FILE_NAME_BYTES - suffix.len()).min(stem.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = stem[..end].trim_end_matches([' ', '.']);
    format!("{stem}{suffix}")
}

/// The media type that a stored file is served with, from the extension of `file_name` and the
/// first bytes `head` (at most `FILE_HEAD_BYTES` of them are looked at). The type that a client
/// claims is never used (§4.6).
pub fn media_type_for(file_name: &str, head: &[u8]) -> &'static str {
    let head = &head[..head.len().min(FILE_HEAD_BYTES)];
    let extension = file_name
        .rsplit_once('.')
        .map_or("", |(_, ext)| ext)
        .to_ascii_lowercase();
    let claimed = match extension.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "txt" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "xml" => "application/xml",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "key" => "application/vnd.apple.keynote",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "odt" => "application/vnd.oasis.opendocument.text",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        _ => return OCTET_STREAM,
    };
    let agrees = match claimed {
        "application/pdf" => head.starts_with(b"%PDF-"),
        "image/png" => head.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => head.starts_with(b"\xFF\xD8\xFF"),
        "image/gif" => head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a"),
        "image/webp" => head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP".as_slice()),
        t if t.starts_with("text/") => !head.contains(&0),
        _ => true,
    };
    if agrees { claimed } else { OCTET_STREAM }
}

/// Finishes a blob that was written in pieces and writes its description (§4.6). Refuses an
/// empty file. The description is immutable: when one exists already, it wins.
///
/// It checks no item and is no version-checked op: the bytes and the description are
/// content-addressed and harmless without a reference.
pub fn seal_file(
    store: &Store,
    writer: BlobWriter,
    raw_name: &str,
    head: &[u8],
) -> Result<StoredFile, OpError> {
    let size = writer.size();
    if size == 0 {
        return Err(invalid("file", "the file is empty"));
    }
    let blob = writer.finish(None)?;
    let file_name = clean_file_name(raw_name);
    let mut media_type = media_type_for(&file_name, head).to_owned();
    let meta = BlobMeta {
        schema: 1,
        sha256: blob,
        size,
        media_type: media_type.clone(),
        file_name: Some(file_name.clone()),
    };
    let path = DocPath::blob_meta(&blob);
    match store.write(&path, &meta.to_bytes(), Expect::Absent, ACTOR) {
        Ok(_) => (),
        Err(error @ StoreError::Stale { .. }) => {
            let existing = store.blob_meta(&blob)?.ok_or(error)?;
            if existing.size != size {
                return Err(invalid(
                    "file",
                    "the stored description of these bytes names another size",
                ));
            }
            media_type = existing.media_type;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(StoredFile {
        blob,
        size,
        media_type,
        file_name,
    })
}

fn read_error(path: &Path, error: std::io::Error) -> OpError {
    invalid("file", format!("{}: {error}", path.display()))
}

fn not_regular(path: &Path) -> OpError {
    invalid("file", format!("{} is not a regular file", path.display()))
}

fn write_error(error: std::io::Error) -> OpError {
    match error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<StoreError>())
    {
        Some(StoreError::TooLarge { limit }) => StoreError::TooLarge { limit: *limit }.into(),
        _ => StoreError::Io(error).into(),
    }
}

// Copies `from` into `to` in pieces, at most `bound` bytes, and returns the first bytes.
fn copy(
    path: &Path,
    from: &mut impl Read,
    to: &mut BlobWriter,
    bound: u64,
) -> Result<Vec<u8>, OpError> {
    let mut head = Vec::with_capacity(FILE_HEAD_BYTES);
    let mut piece = vec![0u8; PIECE];
    let mut total = 0u64;
    loop {
        let n = match from.read(&mut piece) {
            Ok(0) => return Ok(head),
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(read_error(path, error)),
        };
        total += n as u64;
        if total > bound {
            return Err(StoreError::TooLarge { limit: bound }.into());
        }
        let room = FILE_HEAD_BYTES.saturating_sub(head.len());
        head.extend_from_slice(&piece[..n.min(room)]);
        to.write_all(&piece[..n]).map_err(write_error)?;
    }
}

/// Reads a local file into the store: its blob and description, as `seal_file` makes them,
/// named by the last component of `path`. Refuses a path that is not a regular file, an empty
/// file and more than `MAX_BLOB_BYTES`; reads nothing but `path`.
pub fn import_file(store: &Store, path: &Path) -> Result<StoredFile, OpError> {
    let meta = std::fs::metadata(path).map_err(|e| read_error(path, e))?;
    if !meta.is_file() {
        return Err(not_regular(path));
    }
    if meta.len() > MAX_BLOB_BYTES {
        return Err(StoreError::TooLarge {
            limit: MAX_BLOB_BYTES,
        }
        .into());
    }
    let mut file = std::fs::File::open(path).map_err(|e| read_error(path, e))?;
    let opened = file.metadata().map_err(|e| read_error(path, e))?;
    if !opened.is_file() {
        return Err(not_regular(path));
    }
    if opened.len() > MAX_BLOB_BYTES {
        return Err(StoreError::TooLarge {
            limit: MAX_BLOB_BYTES,
        }
        .into());
    }
    let mut writer = store.blob_writer()?;
    let head = copy(path, &mut file, &mut writer, MAX_BLOB_BYTES)?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    seal_file(store, writer, &name, &head)
}

fn check_title(n: usize, title: &str) -> Result<(), OpError> {
    let key = format!("resources[{n}].title");
    if title.trim().is_empty() {
        return Err(invalid(&key, "a file needs a title"));
    }
    if title.contains(['\r', '\n']) {
        return Err(invalid(&key, "expected one line"));
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(invalid(
            &key,
            format!("expected at most {MAX_TITLE_CHARS} characters"),
        ));
    }
    Ok(())
}

/// Adds a resource for a stored file to an item, in one write that checks `expect`, and returns
/// its id. The title is `title`, or else the file's name. Raises `noted.toml` to schema 2 in the
/// same batch when needed. The blob must be in the store; a stale `expect` leaves the bytes and
/// the description unreferenced, and a retry finds the same blob.
pub fn attach_file(
    store: &Store,
    id: &ItemId,
    file: &StoredFile,
    title: Option<String>,
    expect: Expect,
    actor: &str,
) -> Result<(String, Change), OpError> {
    let mut resource_id = String::new();
    let change = change(store, id, expect, actor, |item| {
        if !store.has_blob(&file.blob) {
            return Err(invalid(
                "file",
                "the bytes of the file are not in the store",
            ));
        }
        let title = title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| file.file_name.clone());
        check_title(item.resources.len(), &title)?;
        resource_id = fresh_id(item);
        item.resources.push(Resource {
            id: resource_id.clone(),
            url: String::new(),
            file: Some(file.blob),
            git: None,
            git_ref: None,
            git_pin: None,
            title: Some(title),
            note: None,
            archive: None,
            archived_at: None,
            extra: Default::default(),
        });
        Ok(None)
    })?;
    Ok((resource_id, change))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Endless(u64);

    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.0 as usize);
            buf[..n].fill(7);
            self.0 -= n as u64;
            Ok(n)
        }
    }

    #[test]
    fn a_source_that_yields_more_than_the_bound_is_refused_while_copying() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let bound = 3 * PIECE as u64 + 5;
        let mut writer = store.blob_writer().unwrap();
        let error = copy(
            Path::new("grows"),
            &mut Endless(bound + 1),
            &mut writer,
            bound,
        )
        .unwrap_err();
        assert!(matches!(
            error,
            OpError::Store(StoreError::TooLarge { limit }) if limit == bound
        ));
        let mut again = store.blob_writer().unwrap();
        let head = copy(Path::new("fits"), &mut Endless(bound), &mut again, bound).unwrap();
        assert_eq!(head, vec![7; FILE_HEAD_BYTES]);
        assert_eq!(again.size(), bound);
    }

    #[test]
    fn a_write_error_that_carries_too_large_stays_too_large() {
        let error = write_error(std::io::Error::other(StoreError::TooLarge { limit: 9 }));
        assert!(matches!(
            error,
            OpError::Store(StoreError::TooLarge { limit: 9 })
        ));
        let error = write_error(std::io::Error::other("disk"));
        assert!(matches!(error, OpError::Store(StoreError::Io(_))));
    }

    #[test]
    fn names_are_cleaned_as_the_table_says() {
        let long = format!("{}.pdf", "é".repeat(150));
        let cut = clean_file_name(&long);
        assert!(
            cut.len() <= MAX_FILE_NAME_BYTES && cut.ends_with(".pdf"),
            "{cut}"
        );
        for (raw, want) in [
            ("../../etc/passwd", "passwd"),
            ("C:\\temp\\a.pdf", "a.pdf"),
            ("a\0b", "ab"),
            ("a\nb", "a b"),
            ("a\r\nb", "a b"),
            ("a\u{202E}b\u{200B}c\u{FEFF}d", "abcd"),
            ("...", "file"),
            (".", "file"),
            ("", "file"),
            ("   ", "file"),
            ("  .. a  b ..  ", "a b"),
            ("dir/", "file"),
        ] {
            assert_eq!(clean_file_name(raw), want, "{raw:?}");
        }
    }
}
