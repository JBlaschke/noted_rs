//! The sync state of a store: `.noted/sync/state.json`, the base copies under
//! `.noted/sync/base/` and the token in `.noted/credentials.toml` (§4.1, §4.6, §7.2).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;

use noted_core::limits::MAX_DOC_BYTES;
use noted_core::store::fsio::write_atomic;
use noted_core::{Change, DocPath, Hash, ItemId, Store};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::engine::SyncError;

/// The content of `.noted/sync/state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncState {
    /// The schema of this file: 1.
    pub schema: u32,
    /// The base URL of the server this state belongs to.
    pub remote: String,
    /// The id of the store on both sides.
    pub store_id: ItemId,
    /// The server's sequence number up to which changes were pulled.
    pub last_seq: u64,
    /// When the last sync finished; `None` (JSON `null`) before the first.
    pub last_sync: Option<jiff::Timestamp>,
    /// Per doc the base: the version both sides last agreed on.
    pub docs: BTreeMap<DocPath, DocState>,
}

/// The base of one doc.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocState {
    /// The hash of the base copy under `.noted/sync/base/<path>`.
    pub hash: Hash,
}

impl SyncState {
    /// Reads the state of a store; `None` when it never synced.
    pub fn load(store: &Store) -> Result<Option<SyncState>, SyncError> {
        let path = store.state_dir().join("sync/state.json");
        let state: Option<Self> = read_json(&path)?;
        if state.as_ref().is_some_and(|s| s.schema != 1) {
            return Err(invalid(&path, "unsupported sync state schema"));
        }
        Ok(state)
    }

    /// Writes the state atomically.
    pub fn save(&self, store: &Store) -> Result<(), SyncError> {
        let _lock = lock(store)?;
        self.save_locked(store)
    }

    pub(crate) fn save_locked(&self, store: &Store) -> Result<(), SyncError> {
        write_json(&store.state_dir().join("sync/state.json"), self)
    }
}

/// Reads the base copy of a doc; `None` when there is none.
pub fn read_base(store: &Store, path: &DocPath) -> Result<Option<Vec<u8>>, SyncError> {
    let path = store.state_dir().join("sync/base").join(path.as_str());
    optional(File::open(&path))?
        .map(|file| bounded(file, &path))
        .transpose()
}

/// Writes (`Some`) or removes (`None`) the base copy of a doc, atomically. The caller writes
/// the base copy before the state file.
pub fn write_base(store: &Store, path: &DocPath, bytes: Option<&[u8]>) -> Result<(), SyncError> {
    let _lock = lock(store)?;
    write_base_locked(store, path, bytes)
}

pub(crate) fn write_base_locked(
    store: &Store,
    path: &DocPath,
    bytes: Option<&[u8]>,
) -> Result<(), SyncError> {
    let path = store.state_dir().join("sync/base").join(path.as_str());
    if let Some(bytes) = bytes {
        if bytes.len() as u64 > MAX_DOC_BYTES {
            return Err(invalid(&path, "base exceeds doc size limit"));
        }
        write_atomic(&path, bytes)?;
    } else {
        optional(fs::remove_file(path))?;
    }
    Ok(())
}

/// Reads the token bound to the configured URL; a legacy or nonmatching token is not used.
pub fn load_token(store: &Store) -> Result<Option<String>, SyncError> {
    match configured_url(store)? {
        Some(url) => token_for(store, &url),
        None => Ok(None),
    }
}

pub(crate) fn configured_url(store: &Store) -> Result<Option<String>, SyncError> {
    let cfg = noted_core::config::LocalConfig::load(store.dir()).map_err(|_| {
        invalid(
            &store.state_dir().join("local.toml"),
            "invalid local configuration",
        )
    })?;
    Ok(cfg
        .remote
        .map(|r| crate::remote::base_url(&r.url))
        .transpose()?)
}

pub(crate) fn token_for(store: &Store, url: &str) -> Result<Option<String>, SyncError> {
    let path = store.state_dir().join("credentials.toml");
    let Some(text) = optional(fs::read_to_string(&path))? else {
        return Ok(None);
    };
    let creds: Credentials =
        toml::from_str(&text).map_err(|_| invalid(&path, "invalid credentials file"))?;
    // A legacy token-only file has no trustworthy recipient. Never infer one from today's config.
    Ok((creds.remote.as_deref() == Some(url)).then_some(creds.token))
}

/// Binds a token to the configured URL in a mode-0600 file, or removes the file on `None`.
pub fn save_token(store: &Store, token: Option<&str>) -> Result<(), SyncError> {
    let path = store.state_dir().join("credentials.toml");
    if let Some(token) = token {
        let text = toml::to_string(&Credentials {
            remote: Some(configured_url(store)?.ok_or(SyncError::NoRemote)?),
            token: token.into(),
        })
        .map_err(|_| invalid(&path, "cannot encode credentials"))?;
        let mut file = tempfile::NamedTempFile::new_in(store.state_dir())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
    } else {
        optional(fs::remove_file(path))?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Credentials {
    remote: Option<String>,
    token: String,
}

// Lock the stable device-state directory inode. Even status and dry-run on a never-synced
// store can take this lock without creating a file. Normal store operations lock .noted/lock.
pub(crate) fn lock(store: &Store) -> Result<File, SyncError> {
    let file = File::open(store.state_dir())?;
    fs4::FileExt::lock(&file)?;
    Ok(file)
}

pub(crate) fn optional<T>(r: io::Result<T>) -> io::Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn invalid(path: &Path, reason: impl ToString) -> SyncError {
    SyncError::State {
        path: path.to_owned(),
        reason: reason.to_string(),
    }
}

// Only used to resolve an interrupted write. The latest change of a path is insufficient:
// a user may already have replaced the installed version. Ignore an unfinished tail line.
pub(crate) fn observed(
    store: &Store,
    doc: &DocPath,
    since: u64,
    hash: Option<Hash>,
) -> Result<Option<Change>, SyncError> {
    let path = store.state_dir().join("changes.jsonl");
    let mut reader = BufReader::new(File::open(&path)?);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? != 0 && line.ends_with(b"\n") {
        let change: Change = serde_json::from_slice(&line).map_err(|e| invalid(&path, e))?;
        if change.seq > since && change.path == *doc && change.hash == hash {
            return Ok(Some(change));
        }
        line.clear();
    }
    Ok(None)
}

pub(crate) fn bounded(file: File, path: &Path) -> Result<Vec<u8>, SyncError> {
    let mut bytes = Vec::new();
    file.take(MAX_DOC_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DOC_BYTES {
        return Err(invalid(path, "exceeds doc size limit"));
    }
    Ok(bytes)
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, SyncError> {
    optional(fs::read(path))?
        .map(|b| serde_json::from_slice(&b).map_err(|e| invalid(path, e)))
        .transpose()
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<(), SyncError> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| invalid(path, e))?;
    bytes.push(b'\n');
    Ok(write_atomic(path, &bytes)?)
}
