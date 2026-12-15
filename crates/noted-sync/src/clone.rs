//! `noted clone`: a new local store from a server.

// Stub of WP-00: WP-42 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::path::Path;

use noted_core::Store;

use crate::engine::SyncError;
use crate::remote::Remote;

/// Creates a store in `dir` (missing or empty) with every doc and blob of the remote, the
/// sync state, and a `.noted/local.toml` that names `device` and `remote.url()`. The token
/// is not stored here; see [`crate::state::save_token`].
pub fn clone_store(remote: &dyn Remote, dir: &Path, device: &str) -> Result<Store, SyncError> {
    todo!()
}
