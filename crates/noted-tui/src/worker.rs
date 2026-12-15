//! The worker thread: sync, conflicts and archiving, which may wait for the network (D19).

// Stub of WP-00: WP-20 implements this file (WP-44 the sync parts) and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::sync::mpsc::Sender;

use noted_core::{Expect, ItemId, Store};

use crate::app::{ConflictAction, Msg};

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
}

impl Jobs for StoreJobs {
    fn run(&mut self, job: Job, progress: &Sender<Msg>) -> Msg {
        todo!()
    }
}

/// The handle of the worker thread. The thread ends when the handle is dropped.
#[derive(Debug)]
pub struct Worker {
    jobs: Sender<Job>,
}

impl Worker {
    /// Starts the thread; every answer is sent to `results`.
    pub fn spawn(jobs: Box<dyn Jobs>, results: Sender<Msg>) -> Worker {
        todo!()
    }

    /// Queues a job. Jobs run one after the other.
    pub fn submit(&self, job: Job) {
        todo!()
    }
}
