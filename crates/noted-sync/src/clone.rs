//! `noted clone`: a new local store from a server.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use noted_core::config::{BlobPolicy, LocalConfig, RemoteConfig, StoreConfig};
use noted_core::store::fsio::write_atomic;
use noted_core::store::required_schema;
use noted_core::{DocPath, Store, limits};

use crate::engine::{SyncError, SyncOptions, check_info, fetch, sync};
use crate::remote::{Remote, base_url, protocol};
use crate::state::{DocState, SyncState, optional, write_base};

/// Creates a store in `dir` (missing or empty) with every doc and blob of the remote, the
/// sync state, and a `.noted/local.toml` that names `device` and `remote.url()`. The token
/// is not stored here; see [`crate::state::save_token`].
pub fn clone_store(remote: &dyn Remote, dir: &Path, device: &str) -> Result<Store, SyncError> {
    if let Some(mut entries) = optional(fs::read_dir(dir))?
        && entries.next().transpose()?.is_some()
    {
        return Err(SyncError::NotEmpty(dir.into()));
    }
    let info = remote.info()?;
    check_info(&info, None)?;
    let url = base_url(remote.url())?;
    let path = DocPath::config();
    let (marker, h) =
        fetch(remote, &path, info.store_id)?.ok_or_else(|| protocol("missing store marker"))?;
    let config = StoreConfig::parse(&marker).map_err(|e| protocol(e.to_string()))?;
    let needs = required_schema(&path, &marker);
    if needs > config.schema {
        return Err(SyncError::Inconsistent {
            path,
            needs,
            server: true,
        });
    }

    // Publish the entire clone with one rename. A concurrent arrival in a previously empty
    // destination also prevents that rename. A failed fetch never leaves a partial store there.
    let absolute = std::path::absolute(dir)?;
    let parent = absolute
        .parent()
        .ok_or_else(|| SyncError::NotEmpty(dir.into()))?;
    fs::create_dir_all(parent)?;
    let staging = tempfile::Builder::new()
        .prefix(".noted-clone-")
        .tempdir_in(parent)?;
    write_atomic(&staging.path().join(path.as_str()), &marker)?;
    let store = Store::open(staging.path())?;
    write_atomic(&store.dir().join(".gitignore"), b".noted/\n")?;
    let mut config = LocalConfig::new(device);
    config.remote = Some(RemoteConfig {
        url: url.clone(),
        auto_sync: true,
        interval: limits::AUTO_SYNC_INTERVAL,
        blobs: BlobPolicy::Eager,
    });
    config
        .save(store.dir())
        .map_err(|e| crate::state::invalid(&store.state_dir().join("local.toml"), e))?;
    write_base(&store, &path, Some(&marker))?;
    SyncState {
        schema: 1,
        remote: url,
        store_id: info.store_id,
        last_seq: 0,
        last_sync: None,
        docs: BTreeMap::from([(path, DocState { hash: h })]),
    }
    .save(&store)?;
    sync(
        &store,
        remote,
        &SyncOptions {
            actor: device.into(),
            dry_run: false,
            blobs: BlobPolicy::Eager,
        },
    )?;
    drop(store);
    fs::rename(staging.path(), dir)?;
    Ok(Store::open(dir)?)
}
