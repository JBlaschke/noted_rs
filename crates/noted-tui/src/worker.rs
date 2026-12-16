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
}

impl StoreJobs {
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
        let file = self.open_blob(hash)?;
        let meta = match self.store.blob_meta(&hash) {
            Err(StoreError::Invalid { .. } | StoreError::TooLarge { .. }) => None,
            other => other?,
        };
        let media = meta
            .as_ref()
            .map(|m| m.media_type.to_ascii_lowercase())
            .unwrap_or_default();
        let text = if media.starts_with("text/") && !media.contains('*') {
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

    fn save_blob(&self, hash: noted_core::Hash, path: &Path) -> anyhow::Result<()> {
        use noted_core::limits::MAX_BLOB_BYTES;
        let source = self.open_blob(hash)?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut output = tempfile::NamedTempFile::new_in(parent)?;
        // A manual in-place edit after open_blob must not publish a mixed or partial copy.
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
        output.as_file().sync_all()?;
        output.persist_noclobber(path)?;
        Ok(())
    }
    /// Jobs on `store`, with `actor` as the name of every change.
    pub fn new(store: Store, actor: &str) -> StoreJobs {
        StoreJobs {
            store,
            actor: actor.to_string(),
        }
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
            Job::SaveBlob(hash, path) => {
                Msg::BlobSaved(self.save_blob(hash, &path).map_err(|e| e.to_string()))
            }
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
        }))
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
