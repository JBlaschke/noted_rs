//! The worker thread: sync, conflicts and archiving, which may wait for the network (D19).

use std::sync::mpsc::{self, Sender};

use noted_core::{Expect, ItemId, Store};

use crate::app::{ConflictAction, JobFailed, Msg};

/// Work for the worker thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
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
    /// Jobs on `store`, with `actor` as the name of every change.
    pub fn new(store: Store, actor: &str) -> StoreJobs {
        StoreJobs {
            store,
            actor: actor.to_string(),
        }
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
        // WP-44 supplies the remote-backed arms here. Do not resolve a remote on startup.
        let unavailable = || JobFailed {
            offline: false,
            message: "sync is not available yet".into(),
        };
        match job {
            Job::Sync => {
                let _ = progress.send(Msg::SyncStarted);
                Msg::SyncDone(Box::new(Err(unavailable())))
            }
            Job::Status => Msg::SyncStatus(Box::new(Err(unavailable()))),
            Job::Conflict { id, action } => Msg::ConflictDone {
                id,
                action,
                result: Err(unavailable()),
            },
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
}

impl Worker {
    /// Starts the thread; every answer is sent to `results`.
    pub fn spawn(mut jobs: Box<dyn Jobs>, results: Sender<Msg>) -> Worker {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            for job in receiver {
                let answer = jobs.run(job, &results);
                if results.send(answer).is_err() {
                    break;
                }
            }
        });
        Worker { jobs: sender }
    }

    /// Queues a job. Jobs run one after the other.
    pub fn submit(&self, job: Job) {
        let _ = self.jobs.send(job);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
