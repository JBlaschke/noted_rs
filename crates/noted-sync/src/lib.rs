//! The sync client of `noted`: pull, three-way merge and push against a server, driven by the
//! client (D11, D12, `docs/DESIGN.md` §5.5 and §7).
//!
//! Everything here is blocking (D19): the TUI calls it on its worker thread, the server
//! through `spawn_blocking`.

#![forbid(unsafe_code)]

pub mod clone;
pub mod conflicts;
pub mod engine;
pub mod remote;
pub mod state;

pub use clone::clone_store;
pub use conflicts::{
    Parked, ParkedContent, conflicts, drop_conflict, read_conflict, restore_conflict,
};
pub use engine::{
    ActionKind, SyncAction, SyncError, SyncOptions, SyncReport, SyncStatus, status, sync,
};
pub use noted_core::config::BlobPolicy;
pub use remote::{HttpRemote, Remote, RemoteError, fetch_blob, open_remote};
