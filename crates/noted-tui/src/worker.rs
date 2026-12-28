//! The worker thread: sync, conflicts and archiving, which may wait for the network (D19).

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use noted_core::{Expect, ItemId, Store};
use noted_sync::{RemoteError, SyncError, SyncOptions};

use crate::app::{ConflictAction, Effect, JobFailed, Msg};

/// Serialized local I/O. Only snapshot reads can be retried. Dropping the handle does not
/// join a thread that may be waiting for another process to release the store lock.
pub(crate) struct StoreIo {
    requests: Sender<Effect>,
    replies: Receiver<Msg>,
    reading: bool,
    dirty: bool,
    through: u64,
    retry_at: Option<Instant>,
}

impl StoreIo {
    pub(crate) fn spawn(mut perform: impl FnMut(Effect) -> Msg + Send + 'static) -> Self {
        let (requests, jobs) = mpsc::channel();
        let (results, replies) = mpsc::channel();
        std::thread::spawn(move || {
            for job in jobs {
                if results.send(perform(job)).is_err() {
                    break;
                }
            }
        });
        Self::connected(requests, replies)
    }

    fn connected(requests: Sender<Effect>, replies: Receiver<Msg>) -> Self {
        Self {
            requests,
            replies,
            dirty: true,
            reading: false,
            through: 0,
            retry_at: None,
        }
    }

    pub(crate) fn changed(&mut self, seq: u64) {
        self.through = self.through.max(seq);
        if !self.reading {
            self.dirty = true;
        }
    }

    pub(crate) fn submit(&mut self, effect: Effect) -> io::Result<()> {
        if matches!(effect, Effect::Reload) {
            self.dirty = true;
            Ok(())
        } else {
            self.send(effect)
        }
    }

    fn send(&self, effect: Effect) -> io::Result<()> {
        self.requests
            .send(effect)
            .map_err(|_| io::Error::other("store worker stopped"))
    }

    pub(crate) fn poll(&mut self, now: Instant, messages: &mut VecDeque<Msg>) -> io::Result<()> {
        loop {
            let msg = match self.replies.try_recv() {
                Ok(msg) => msg,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err(io::Error::other("store worker stopped"));
                }
            };
            match msg {
                Msg::Reloaded(ref s) => {
                    self.reading = false;
                    self.dirty |= s.seq < self.through;
                    // The in-flight read may predate a change or outcome we already saw.
                    if !self.dirty {
                        messages.push_back(msg);
                    }
                }
                Msg::Failed(_) => {
                    // Only a snapshot answers with Failed; OpDone/ItemLoaded own their errors.
                    self.reading = false;
                    self.dirty = true;
                    self.retry_at = Some(now + Duration::from_secs(1));
                    messages.push_back(msg);
                }
                other => {
                    if matches!(other, Msg::OpDone(_)) {
                        self.dirty = true;
                    }
                    messages.push_back(other);
                }
            }
        }
        if self.dirty && !self.reading && self.retry_at.is_none_or(|t| now >= t) {
            self.send(Effect::Reload)?;
            self.dirty = false;
            self.reading = true;
            self.retry_at = None;
        }
        Ok(())
    }
}

/// Work for the worker thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Verify or fetch the selected archived copy for opening.
    OpenBlob {
        /// Identifies this open even if another open asks for the same bytes.
        request: u64,
        /// The selected archive.
        hash: noted_core::Hash,
    },
    /// Export verified archive bytes to a new, explicitly named file.
    SaveBlob(noted_core::Hash, PathBuf),
    /// Expand the typed path, `ops::import_file`, then `ops::attach_file`; answered with
    /// `Msg::OpDone` for `OpRequest::AttachFile`.
    AttachFile {
        /// The item.
        id: ItemId,
        /// The text that was typed, untouched.
        path: String,
        /// The title; `None` names the resource by the file's name.
        title: Option<String>,
        /// The hash the view last saw.
        expect: Expect,
    },
    /// Verify a file's bytes, copy them to a private temporary directory and start the
    /// system's viewer; answered with `Msg::BlobOpened` for `request`.
    OpenFile {
        /// Identifies this open.
        request: u64,
        /// The blob of the file resource.
        hash: noted_core::Hash,
    },
    /// `noted_sync::sync`; answered with `Msg::SyncStarted`, then `Msg::SyncDone`.
    Sync,
    /// `noted_sync::status`; answered with `Msg::SyncStatus`.
    Status,
    /// Show, restore or drop a parked conflict; answered with `Msg::ConflictDone`.
    Conflict {
        /// The id of the parked conflict.
        id: String,
        /// What to do with it.
        action: ConflictAction,
    },
    /// `noted_archive::archive_url`, then `ops::set_archive`; answered with
    /// `Msg::ArchiveDone`.
    Archive {
        /// The item.
        id: ItemId,
        /// The resource id.
        resource: String,
        /// The hash the view last saw.
        expect: Expect,
    },
}

/// What carries out a [`Job`]. Tests pass a fake.
pub trait Jobs: Send + 'static {
    /// Carries out one job; blocks until it is done. Messages that precede the answer
    /// (`Msg::SyncStarted`) go to `progress`.
    fn run(&mut self, job: Job, progress: &Sender<Msg>) -> Msg;
}

/// The real [`Jobs`]: the store, its remote and the archiver.
#[derive(Debug, Clone)]
pub struct StoreJobs {
    store: Store,
    actor: String,
    environment: Environment,
    copies: Copies,
}

/// Starts a program with arguments and no shell; the default starts the system's viewer.
pub type Launcher = Arc<dyn Fn(&str, &[std::ffi::OsString]) -> io::Result<()> + Send + Sync>;

/// What `AttachFile` and `OpenFile` read from the process, held as data so that a test can
/// give another one.
#[derive(Clone)]
struct Environment {
    home: Option<std::ffi::OsString>,
    directory: Option<PathBuf>,
    launcher: Launcher,
}

impl std::fmt::Debug for Environment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Environment")
            .field("home", &self.home)
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

/// The private directories that `OpenFile` made. They go when the last holder is dropped or
/// when a [`CopiesGuard`] is.
#[derive(Debug, Clone, Default)]
struct Copies(Arc<std::sync::Mutex<CopyList>>);

/// The directories of the copies and whether the TUI has ended; one lock holds both, so that a
/// job that is still queued when the guard is dropped can neither keep a directory nor start
/// a viewer.
#[derive(Debug, Default)]
struct CopyList {
    closed: bool,
    directories: Vec<tempfile::TempDir>,
}

impl Copies {
    fn closed(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).closed
    }
}

/// Removes the temporary copies of `OpenFile` when the TUI exits, also while the worker
/// thread is still alive, and closes the list: a later `OpenFile` removes its own directory
/// and starts nothing.
#[derive(Debug)]
pub(crate) struct CopiesGuard(Copies);

impl Drop for CopiesGuard {
    fn drop(&mut self) {
        let mut list = (self.0).0.lock().unwrap_or_else(|e| e.into_inner());
        list.closed = true;
        list.directories.clear();
    }
}

fn start_viewer(program: &str, args: &[std::ffi::OsString]) -> io::Result<()> {
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    // The opener returns at once; reap it without waiting for the viewer's window.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The program that opens a file with the system's viewer.
const VIEWER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

/// The extension that belongs to a stored type that `OpenFile` acts on: the first one that
/// the table of `DESIGN.md` §4.6 lists, `None` for any other type (the table without
/// `application/octet-stream`, `text/html`, `application/xml` and `image/svg+xml`).
pub(crate) fn viewer_extension(media_type: &str) -> Option<&'static str> {
    Some(match media_type.to_ascii_lowercase().as_str() {
        "application/pdf" => "pdf",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "text/plain" => "txt",
        "text/markdown" => "md",
        "text/csv" => "csv",
        "application/json" => "json",
        "application/vnd.ms-powerpoint" => "ppt",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        "application/vnd.oasis.opendocument.presentation" => "odp",
        "application/vnd.apple.keynote" => "key",
        "application/msword" => "doc",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.oasis.opendocument.text" => "odt",
        "application/vnd.ms-excel" => "xls",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.oasis.opendocument.spreadsheet" => "ods",
        "application/zip" => "zip",
        "application/gzip" => "gz",
        _ => return None,
    })
}

/// The name of the copy that `OpenFile` makes: the cleaned stem of the stored name with every
/// `.` of it replaced by `_`, and the extension of the type: the copy has exactly one
/// extension, so that no opener sees an inner one (`x.command.gz` is `x_command.gz`).
pub(crate) fn copy_name(stored: Option<&str>, extension: &str) -> String {
    let cleaned = noted_core::ops::clean_file_name(stored.unwrap_or(""));
    let stem = match cleaned.rsplit_once('.') {
        Some((stem, _)) => stem,
        None => &cleaned,
    };
    let stem = stem.trim_matches([' ', '.']).replace('.', "_");
    let stem = if stem.is_empty() { "file" } else { &stem };
    format!("{stem}.{extension}")
}

/// What the typed path of `f` means: one pair of quotes and the backslash before a space
/// are dropped, `~` and `~/` are the home directory, a relative path is the process's.
/// `None` when the text is empty or its `~` has no home to stand for.
fn expand_path(typed: &str, environment: &Environment) -> Option<PathBuf> {
    let text = typed.trim();
    let unquoted = ['"', '\'']
        .iter()
        .find_map(|q| text.strip_prefix(*q)?.strip_suffix(*q))
        .unwrap_or(text);
    let text = unquoted.replace("\\ ", " ");
    if text.is_empty() {
        return None;
    }
    let path = if text == "~" || text.starts_with("~/") {
        let home = environment.home.as_ref().filter(|h| !h.is_empty())?;
        let rest = text[1..].trim_start_matches('/');
        let mut path = PathBuf::from(home);
        if !rest.is_empty() {
            path.push(rest);
        }
        path
    } else {
        PathBuf::from(&text)
    };
    Some(match &environment.directory {
        Some(directory) if path.is_relative() => directory.join(path),
        _ => path,
    })
}

/// Copies `source` and fails unless the bytes hash to `hash`: a manual in-place edit after
/// `open_blob` must not publish a mixed or partial copy.
fn copy_into(source: File, output: &mut File, hash: noted_core::Hash) -> anyhow::Result<()> {
    use noted_core::limits::MAX_BLOB_BYTES;
    let mut reader = io::BufReader::new(source.take(MAX_BLOB_BYTES + 1));
    let mut digest = noted_core::hash::Hasher::new();
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            break;
        }
        output.write_all(chunk)?;
        digest.update(chunk);
        let n = chunk.len();
        reader.consume(n);
    }
    anyhow::ensure!(digest.finish() == hash, "archive changed while saving");
    Ok(())
}

fn copy_verified(source: File, target: &Path, hash: noted_core::Hash) -> anyhow::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(target)?;
    copy_into(source, &mut output, hash)?;
    output.sync_all()?;
    Ok(())
}

fn mib(bytes: u64) -> String {
    format!("{} MiB", bytes / (1024 * 1024))
}

impl StoreJobs {
    /// Jobs whose home directory, process directory and viewer are given, for a test.
    pub fn with_environment(
        store: Store,
        actor: &str,
        home: Option<std::ffi::OsString>,
        directory: Option<PathBuf>,
        launcher: Launcher,
    ) -> StoreJobs {
        StoreJobs {
            store,
            actor: actor.to_string(),
            environment: Environment {
                home,
                directory,
                launcher,
            },
            copies: Copies::default(),
        }
    }

    pub(crate) fn copies_guard(&self) -> CopiesGuard {
        CopiesGuard(self.copies.clone())
    }

    /// The typed path to a file that can be imported, or the message of §9.
    fn typed_file(&self, typed: &str) -> Result<PathBuf, String> {
        let shown = typed.trim();
        let Some(path) = expand_path(typed, &self.environment) else {
            return Err(format!("no such file: {shown}"));
        };
        let meta = match std::fs::metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(format!("no such file: {shown}"));
            }
            Err(e) => return Err(format!("cannot read {shown}: {e}")),
        };
        if meta.is_dir() {
            return Err(format!("{shown} is a directory"));
        }
        if !meta.is_file() {
            return Err(format!("{shown} is not a regular file"));
        }
        if meta.len() == 0 {
            return Err(format!("{shown} is empty"));
        }
        if meta.len() > noted_core::limits::MAX_BLOB_BYTES {
            return Err(format!(
                "{shown} is larger than {}",
                mib(noted_core::limits::MAX_BLOB_BYTES)
            ));
        }
        Ok(path)
    }

    fn attach_file(&self, id: ItemId, path: String, title: Option<String>, expect: Expect) -> Msg {
        use noted_core::ops;
        let failed = |stale: bool, message: String| crate::app::OpFailed { stale, message };
        let result = self
            .typed_file(&path)
            .map_err(|message| failed(false, message))
            .and_then(|file| {
                let stored = ops::import_file(&self.store, &file)
                    .map_err(|e| failed(false, e.to_string()))?;
                ops::attach_file(
                    &self.store,
                    &id,
                    &stored,
                    title.clone(),
                    expect,
                    &self.actor,
                )
                .map_err(|e| {
                    if e.is_stale() {
                        failed(
                            true,
                            "changed meanwhile; the file is stored, press f again".into(),
                        )
                    } else {
                        failed(false, e.to_string())
                    }
                })
            })
            .map(|(resource, change)| crate::app::OpOk {
                created: None,
                resource: Some(resource),
                changes: vec![change],
            });
        Msg::OpDone(Box::new(crate::app::OpDone {
            owner: crate::app::ViewId::Item,
            request: crate::app::OpRequest::AttachFile {
                id,
                path,
                title,
                expect,
            },
            result,
        }))
    }

    /// The bytes of a blob as an opened file, or why they cannot be used: bytes that do not
    /// hash to their name "do not verify", every other failure is "not here yet" with its
    /// reason (`open_blob` has fetched what the lazy policy lets it fetch by then).
    fn verified_blob(&self, hash: noted_core::Hash) -> anyhow::Result<File> {
        use noted_core::StoreError;
        self.open_blob(hash)
            .map_err(|error| match error.downcast_ref::<StoreError>() {
                Some(StoreError::BlobMismatch { .. } | StoreError::TooLarge { .. }) => {
                    anyhow::anyhow!("the stored bytes do not verify against their hash")
                }
                _ => anyhow::anyhow!("not here yet: {error}"),
            })
    }

    fn open_file(&self, hash: noted_core::Hash) -> Result<String, String> {
        use std::os::unix::fs::PermissionsExt;
        let meta = match self.store.blob_meta(&hash) {
            Ok(Some(meta)) => meta,
            Ok(None) => return Err("not here yet: the file's description is missing".into()),
            Err(e) => return Err(format!("not here yet: its description cannot be read: {e}")),
        };
        let Some(extension) = viewer_extension(&meta.media_type) else {
            return Err(format!(
                "{} is not opened from here; s saves a copy",
                meta.media_type
            ));
        };
        if self.copies.closed() {
            return Err("the terminal UI has ended".into());
        }
        let source = self.verified_blob(hash).map_err(|e| e.to_string())?;
        let name = copy_name(meta.file_name.as_deref(), extension);
        let directory = tempfile::Builder::new()
            .prefix("noted-open-")
            .tempdir()
            .map_err(|e| format!("cannot make a temporary directory: {e}"))?;
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("cannot protect the temporary directory: {e}"))?;
        let target = directory.path().join(&name);
        copy_verified(source, &target, hash).map_err(|e| e.to_string())?;
        // The check and the start are under one lock with the list: once the guard has closed
        // it, the directory goes (it is dropped here) and no viewer starts.
        let mut copies = self.copies.0.lock().unwrap_or_else(|e| e.into_inner());
        if copies.closed {
            return Err("the terminal UI has ended".into());
        }
        (self.environment.launcher)(VIEWER, &[target.into_os_string()])
            .map_err(|e| format!("cannot start {VIEWER}: {e}"))?;
        copies.directories.push(directory);
        Ok(format!("opened {name}"))
    }

    fn open_blob(&self, hash: noted_core::Hash) -> anyhow::Result<File> {
        use noted_core::StoreError;
        use noted_core::config::{BlobPolicy, LocalConfig};
        let store = &self.store;
        match store.open_blob(&hash) {
            Ok(Some(file)) => return Ok(file),
            local @ (Ok(None)
            | Err(StoreError::BlobMismatch { .. } | StoreError::TooLarge { .. })) => {
                if !LocalConfig::load(store.dir())?
                    .remote
                    .is_some_and(|r| r.blobs == BlobPolicy::Lazy)
                    || store.blob_meta(&hash)?.is_none()
                {
                    local?;
                    anyhow::bail!("blob {hash} is not available locally");
                }
                let remote = noted_sync::open_remote(store)?;
                anyhow::ensure!(
                    noted_sync::remote::fetch_blob(store, &remote, &hash)?,
                    "blob {hash} not found on remote"
                );
            }
            Err(e) => return Err(e.into()),
        }
        store
            .open_blob(&hash)?
            .ok_or_else(|| anyhow::anyhow!("blob {hash} is not available locally"))
    }

    fn preview_blob(&self, hash: noted_core::Hash) -> anyhow::Result<String> {
        use noted_core::{StoreError, limits::ARCHIVE_PREVIEW_BYTES};
        let file = self.verified_blob(hash)?;
        let meta = match self.store.blob_meta(&hash) {
            Err(StoreError::Invalid { .. } | StoreError::TooLarge { .. }) => None,
            other => other?,
        };
        let media = meta
            .as_ref()
            .map(|m| m.media_type.to_ascii_lowercase())
            .unwrap_or_default();
        let readable =
            media.starts_with("text/") || media == "application/json" || media == "application/xml";
        let text = if readable && !media.contains('*') {
            let mut bytes = Vec::new();
            file.take(ARCHIVE_PREVIEW_BYTES + 1)
                .read_to_end(&mut bytes)?;
            let truncated = bytes.len() as u64 > ARCHIVE_PREVIEW_BYTES;
            bytes.truncate(ARCHIVE_PREVIEW_BYTES as usize);
            let decoded = if media == "text/html" {
                noted_archive::inline::readable_html(&bytes)
            } else {
                String::from_utf8_lossy(&bytes).into_owned()
            };
            // The terminal interprets control characters even when no browser is involved.
            let mut plain: String = decoded
                .chars()
                .filter_map(|c| match c {
                    '\t' => Some(' '),
                    '\n' => Some('\n'),
                    c if c.is_control() => None,
                    c => Some(c),
                })
                .collect();
            if truncated {
                plain.push_str("\n[preview truncated; save for the complete archive]");
            } else if plain.trim().is_empty() {
                plain = "no readable text in this archive".into();
            }
            plain
        } else {
            "no text preview for this file type".into()
        };
        Ok(text)
    }

    /// Saves a copy of the blob as a new file at the typed path, which is read like the path of
    /// `f` (`~`, quotes, `\ `). The copy is made beside its destination and moved there only if
    /// nothing is there; every refusal is said by the typed text, without a temporary path or
    /// an OS error number, and leaves nothing behind.
    fn save_blob(&self, hash: noted_core::Hash, typed: &Path) -> Result<(), String> {
        let shown = typed.to_string_lossy().trim().to_owned();
        let Some(path) = expand_path(&shown, &self.environment) else {
            return Err(if shown.is_empty() {
                "type the path of the copy".into()
            } else {
                format!("{shown}: ~ is not a home directory here")
            });
        };
        if shown.ends_with('/') || path.file_name().is_none() {
            return Err(format!("{shown} is not a file name"));
        }
        let source = self.verified_blob(hash).map_err(|e| e.to_string())?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        match std::fs::metadata(parent) {
            Ok(meta) if meta.is_dir() => (),
            Ok(_) => return Err(format!("the folder of {shown} is not a folder")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(format!("the folder of {shown} does not exist"));
            }
            Err(e) => return Err(format!("cannot save {shown}: {}", e.kind())),
        }
        // A symlink, also a dangling one, and a directory count as "there".
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(format!("{shown} exists"));
        }
        let cannot = |e: &io::Error| format!("cannot save {shown}: {}", e.kind());
        let mut output = tempfile::NamedTempFile::new_in(parent).map_err(|e| cannot(&e))?;
        copy_into(source, output.as_file_mut(), hash).map_err(|e| match e.downcast_ref() {
            Some(io) => cannot(io),
            None => e.to_string(),
        })?;
        output.as_file().sync_all().map_err(|e| cannot(&e))?;
        output.persist_noclobber(&path).map_err(|e| {
            if e.error.kind() == io::ErrorKind::AlreadyExists {
                format!("{shown} exists")
            } else {
                cannot(&e.error)
            }
        })?;
        Ok(())
    }

    /// Jobs on `store`, with `actor` as the name of every change.
    pub fn new(store: Store, actor: &str) -> StoreJobs {
        StoreJobs::with_environment(
            store,
            actor,
            std::env::var_os("HOME"),
            None,
            Arc::new(start_viewer),
        )
    }

    fn sync(&self) -> Result<noted_sync::SyncReport, SyncError> {
        let remote = noted_sync::open_remote(&self.store)?;
        let config = noted_core::config::LocalConfig::load(self.store.dir()).map_err(|_| {
            SyncError::State {
                path: self.store.state_dir().join("local.toml"),
                reason: "invalid local configuration".into(),
            }
        })?;
        let options = SyncOptions {
            dry_run: false,
            blobs: config.remote.ok_or(SyncError::NoRemote)?.blobs,
            actor: self.actor.clone(),
        };
        noted_sync::sync(&self.store, &remote, &options)
    }

    fn archive(&self, id: &ItemId, resource: &str, expect: Expect) -> anyhow::Result<Vec<String>> {
        let (item, hash) = noted_core::ops::load_item(&self.store, id)?;
        anyhow::ensure!(
            expect == Expect::Hash(hash),
            "item changed; reload before archiving"
        );
        let link = item
            .resources
            .iter()
            .find(|r| r.id == resource)
            .ok_or_else(|| anyhow::anyhow!("resource {resource} not found"))?;
        anyhow::ensure!(
            link.kind() == noted_core::item::ResourceKind::Link,
            "only a link has an archived copy"
        );
        let options =
            noted_archive::ArchiveOptions::from_config(&self.store.config()?.archive, false);
        let archived = noted_archive::archive_url(&self.store, &link.url, &options)?;
        noted_core::ops::set_archive(
            &self.store,
            id,
            resource,
            &archived.blob,
            archived.title.as_deref(),
            expect,
            &self.actor,
        )?;
        Ok(archived.warnings)
    }
}

impl Jobs for StoreJobs {
    fn run(&mut self, job: Job, progress: &Sender<Msg>) -> Msg {
        let failed = |error: SyncError| JobFailed {
            offline: matches!(error, SyncError::Remote(RemoteError::Transport(_))),
            message: error.to_string(),
        };
        match job {
            Job::OpenBlob { request, hash } => Msg::BlobOpened {
                request,
                result: self.preview_blob(hash).map_err(|err| err.to_string()),
            },
            Job::SaveBlob(hash, path) => Msg::BlobSaved(self.save_blob(hash, &path)),
            Job::AttachFile {
                id,
                path,
                title,
                expect,
            } => self.attach_file(id, path, title, expect),
            Job::OpenFile { request, hash } => Msg::BlobOpened {
                request,
                result: self.open_file(hash),
            },
            Job::Sync => {
                let _ = progress.send(Msg::SyncStarted);
                Msg::SyncDone(Box::new(self.sync().map_err(failed)))
            }
            Job::Status => {
                Msg::SyncStatus(Box::new(noted_sync::status(&self.store).map_err(failed)))
            }
            Job::Conflict { id, action } => {
                let result = match action {
                    ConflictAction::Show => {
                        noted_sync::read_conflict(&self.store, &id).map(|c| Some(Box::new(c)))
                    }
                    ConflictAction::Restore => {
                        noted_sync::restore_conflict(&self.store, &id, &self.actor).map(|_| None)
                    }
                    ConflictAction::Drop => {
                        noted_sync::drop_conflict(&self.store, &id).map(|()| None)
                    }
                };
                Msg::ConflictDone {
                    id,
                    action,
                    result: result.map_err(failed),
                }
            }
            Job::Archive {
                id,
                resource,
                expect,
            } => {
                let result = self.archive(&id, &resource, expect).map_err(|e| JobFailed {
                    offline: false,
                    message: e.to_string(),
                });
                Msg::ArchiveDone {
                    id,
                    resource,
                    result,
                }
            }
        }
    }
}

/// The handle of the worker thread. The thread ends when the handle is dropped.
#[derive(Debug)]
pub struct Worker {
    jobs: Sender<Job>,
    sync_queued: Arc<AtomicBool>,
}

impl Worker {
    /// Starts the thread; every answer is sent to `results`.
    pub fn spawn(mut jobs: Box<dyn Jobs>, results: Sender<Msg>) -> Worker {
        let (sender, receiver) = mpsc::channel();
        let sync_queued = Arc::new(AtomicBool::new(false));
        let running = Arc::clone(&sync_queued);
        std::thread::spawn(move || {
            for job in receiver {
                let is_sync = job == Job::Sync;
                let answer = jobs.run(job, &results);
                if is_sync {
                    running.store(false, Ordering::Release);
                }
                if results.send(answer).is_err() {
                    break;
                }
            }
        });
        Worker {
            jobs: sender,
            sync_queued,
        }
    }

    /// Queues a job. Jobs run one after the other.
    pub fn submit(&self, job: Job) {
        if job == Job::Sync && self.sync_queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.jobs.send(job);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reloaded(seq: u64) -> Msg {
        Msg::Reloaded(Box::new(crate::app::Snapshot {
            config: noted_core::config::StoreConfig::new(
                noted_core::ItemId::from_parts(0, 0),
                "fixture",
            ),
            config_hash: noted_core::Hash::of(&[]),
            store_name: format!("revision {seq}"),
            seq,
            index: Default::default(),
            workflows: vec![],
            default_workflow: "simple".into(),
            clone_dirs: Default::default(),
            repos_dir: Default::default(),
        }))
    }

    #[test]
    fn an_archive_job_for_a_repository_is_refused_before_anything_is_fetched() {
        use noted_core::{Expect, Kind, ops};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "fixture").unwrap();
        let (id, _) = ops::create_item(
            &store,
            &noted_core::Index::default(),
            ops::NewItem {
                kind: Kind::Note,
                title: "a note".into(),
                ..Default::default()
            },
            "fixture",
        )
        .unwrap();
        let (_, hash) = ops::load_item(&store, &id).unwrap();
        let (rid, _) = ops::add_repository(
            &store,
            &id,
            ops::NewRepository {
                input: noted_core::repository::RepoInput {
                    address: "https://example.invalid/team/noted.git".into(),
                    git_ref: None,
                },
                title: None,
                note: None,
            },
            Expect::Hash(hash),
            "fixture",
        )
        .unwrap();
        let (item, hash) = ops::load_item(&store, &id).unwrap();
        let before = store.list().unwrap();
        let jobs = StoreJobs::new(store, "fixture");
        let error = jobs
            .archive(&id, &rid, Expect::Hash(hash))
            .unwrap_err()
            .to_string();
        assert_eq!(error, "only a link has an archived copy");
        assert_eq!(item.resources.len(), 1);
        assert_eq!(jobs.store.list().unwrap(), before, "nothing was written");
    }

    #[test]
    fn the_copies_guard_removes_the_private_directories_while_the_worker_lives() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "fixture").unwrap();
        let jobs = StoreJobs::new(store, "fixture");
        let kept = tempfile::Builder::new()
            .prefix("noted-open-")
            .tempdir()
            .unwrap();
        let path = kept.path().to_path_buf();
        jobs.copies.0.lock().unwrap().directories.push(kept);
        let guard = jobs.copies_guard();
        assert!(path.exists());
        drop(guard);
        assert!(!path.exists());
        drop(jobs);
    }

    #[test]
    fn an_open_that_runs_after_the_guard_was_dropped_leaves_no_directory_and_starts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "fixture").unwrap();
        let blob = store.put_blob(b"%PDF-1.4\n%%EOF\n").unwrap();
        let meta = noted_core::BlobMeta {
            schema: 1,
            sha256: blob,
            size: 15,
            media_type: "application/pdf".into(),
            file_name: Some("late.pdf".into()),
        };
        store
            .write(
                &noted_core::DocPath::blob_meta(&blob),
                &meta.to_bytes(),
                Expect::Absent,
                "fixture",
            )
            .unwrap();
        let launched = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = launched.clone();
        let launcher: Launcher = Arc::new(move |_, _| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        });
        let mut jobs = StoreJobs::with_environment(store, "fixture", None, None, launcher);
        // The TUI ends while the open is still queued.
        drop(jobs.copies_guard());
        let answer = jobs.run(
            Job::OpenFile {
                request: 4,
                hash: blob,
            },
            &mpsc::channel().0,
        );
        assert!(
            matches!(&answer, Msg::BlobOpened { result: Err(_), .. }),
            "{answer:?}"
        );
        assert_eq!(launched.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(jobs.copies.0.lock().unwrap().directories.is_empty());
    }

    #[test]
    fn failed_read_retries_without_another_notification() {
        let (tx, jobs) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let mut store = StoreIo::connected(tx, rx);
        let mut messages = VecDeque::new();
        let now = Instant::now();
        store.poll(now, &mut messages).unwrap();
        assert_eq!(jobs.try_recv(), Ok(Effect::Reload));
        results.send(reloaded(6)).unwrap();
        store.poll(now, &mut messages).unwrap();
        let mut ui = crate::State::default();
        crate::update(&mut ui, messages.pop_front().unwrap());
        assert_eq!(ui.shared.store_name, "revision 6");
        assert!(jobs.try_recv().is_err());

        store.changed(7);
        store.poll(now, &mut messages).unwrap();
        assert_eq!(jobs.try_recv(), Ok(Effect::Reload));
        results.send(Msg::Failed("read failed".into())).unwrap();
        store.poll(now, &mut messages).unwrap();
        assert!(matches!(messages.pop_front(), Some(Msg::Failed(_))));
        store
            .poll(now + Duration::from_millis(950), &mut messages)
            .unwrap();
        assert!(jobs.try_recv().is_err());
        store
            .poll(now + Duration::from_secs(1), &mut messages)
            .unwrap();
        assert_eq!(jobs.try_recv(), Ok(Effect::Reload));
        results.send(reloaded(7)).unwrap();
        store
            .poll(now + Duration::from_secs(2), &mut messages)
            .unwrap();
        crate::update(&mut ui, messages.pop_front().unwrap());
        assert_eq!(ui.shared.store_name, "revision 7");
        assert!(jobs.try_recv().is_err());
    }

    #[test]
    fn changes_during_a_read_are_coalesced_through_the_latest_sequence() {
        let (tx, jobs) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let mut store = StoreIo::connected(tx, rx);
        let mut messages = VecDeque::new();
        let now = Instant::now();
        store.poll(now, &mut messages).unwrap();
        assert_eq!(jobs.try_recv(), Ok(Effect::Reload));
        for seq in 2..10 {
            store.changed(seq);
            store.poll(now, &mut messages).unwrap();
        }
        assert!(jobs.try_recv().is_err());
        results.send(reloaded(1)).unwrap();
        store.poll(now, &mut messages).unwrap();
        assert!(messages.is_empty());
        assert_eq!(jobs.try_recv(), Ok(Effect::Reload));
        results.send(reloaded(9)).unwrap();
        store.poll(now, &mut messages).unwrap();
        assert!(matches!(messages.pop_front(),Some(Msg::Reloaded(s)) if s.seq==9));
        assert!(jobs.try_recv().is_err());
    }

    #[test]
    fn simultaneous_sync_requests_run_once_and_allow_a_retry() {
        struct Paused(Receiver<()>);
        impl Jobs for Paused {
            fn run(&mut self, job: Job, progress: &Sender<Msg>) -> Msg {
                if job == Job::Sync {
                    progress.send(Msg::SyncStarted).unwrap();
                    self.0.recv().unwrap();
                    Msg::SyncDone(Box::new(Ok(Default::default())))
                } else {
                    Msg::Quit
                }
            }
        }
        let (resume, paused) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let worker = Worker::spawn(Box::new(Paused(paused)), tx);
        worker.submit(Job::Sync);
        assert_eq!(rx.recv().unwrap(), Msg::SyncStarted);
        worker.submit(Job::Sync);
        worker.submit(Job::Status);
        resume.send(()).unwrap();
        assert!(matches!(rx.recv().unwrap(), Msg::SyncDone(_)));
        assert_eq!(rx.recv().unwrap(), Msg::Quit);
        worker.submit(Job::Sync);
        resume.send(()).unwrap();
        assert_eq!(rx.recv().unwrap(), Msg::SyncStarted);
        assert!(matches!(rx.recv().unwrap(), Msg::SyncDone(_)));
    }

    #[test]
    fn worker_delivers_progress_and_results_in_submission_order() {
        struct Fake;
        impl Jobs for Fake {
            fn run(&mut self, job: Job, progress: &Sender<Msg>) -> Msg {
                match job {
                    Job::Sync => {
                        progress.send(Msg::SyncStarted).unwrap();
                        Msg::SyncDone(Box::new(Ok(Default::default())))
                    }
                    Job::Status => Msg::Quit,
                    _ => unreachable!(),
                }
            }
        }
        let (tx, rx) = mpsc::channel();
        let worker = Worker::spawn(Box::new(Fake), tx);
        worker.submit(Job::Sync);
        worker.submit(Job::Status);
        drop(worker);
        assert_eq!(
            rx.into_iter().collect::<Vec<_>>(),
            [
                Msg::SyncStarted,
                Msg::SyncDone(Box::new(Ok(Default::default()))),
                Msg::Quit
            ]
        );
    }
}
