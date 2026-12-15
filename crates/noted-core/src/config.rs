//! Configuration: `noted.toml` (synced), `.noted/local.toml` (this device) and the user-wide
//! `config.toml`; store discovery and the precedence chain (§4.5).

// Stub of WP-00: WP-14 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::id::ItemId;
use crate::item::FormatError;

/// The store schema this code reads and writes.
pub const SCHEMA: u32 = 1;
/// The name of the device-state directory inside a store.
pub const STATE_DIR: &str = ".noted";
/// The environment variable that names the store directory.
pub const ENV_STORE: &str = "NOTED_STORE";
/// The environment variable that names the server configuration file (§10.1).
pub const ENV_CONFIG: &str = "NOTED_CONFIG";

/// The content of `noted.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreConfig {
    /// The schema of the store; this code supports [`SCHEMA`].
    pub schema: u32,
    /// The store id, a ULID set by `noted init`. Never changes.
    pub id: ItemId,
    /// The name shown to users.
    pub name: String,
    /// The `[todo]` table.
    pub todo: TodoConfig,
    /// The `[archive]` table.
    pub archive: ArchiveConfig,
}

/// The `[todo]` table of `noted.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoConfig {
    /// The workflow of a todo that is created without one. Default: `simple`.
    pub default_workflow: String,
}

/// The `[archive]` table of `noted.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveConfig {
    /// The most an archive fetch may download. Default: [`crate::limits::ARCHIVE_MAX_BYTES`].
    pub max_bytes: u64,
    /// An external archiver with the placeholders `{url}` and `{out}`; empty = built in.
    pub command: Vec<String>,
}

/// The content of `.noted/local.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalConfig {
    /// The name of this device; the second half of the actor name.
    pub device: String,
    /// The `[remote]` table; `None` for a store without a remote.
    pub remote: Option<RemoteConfig>,
    /// The `[ui]` table.
    pub ui: UiConfig,
}

/// The `[remote]` table of `.noted/local.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteConfig {
    /// The base URL of the server, without `/api/v1`.
    pub url: String,
    /// Whether the TUI syncs by itself. Default: true.
    pub auto_sync: bool,
    /// The time between two automatic syncs, written as `5m`, `90s` or `1h`. Default:
    /// [`crate::limits::AUTO_SYNC_INTERVAL`].
    pub interval: Duration,
    /// When blob bytes are fetched. Default: eager.
    pub blobs: BlobPolicy,
}

/// When the bytes of a blob are fetched from the remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlobPolicy {
    /// During every sync.
    #[default]
    Eager,
    /// Only when the blob is opened.
    Lazy,
}

/// A `[ui]` table. `None` means "not set here": the next source in the precedence chain
/// decides.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UiConfig {
    /// Draw with ASCII characters only.
    pub ascii: Option<bool>,
}

/// The content of the user-wide `<config dir>/noted/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UserConfig {
    /// The store used when no other rule finds one.
    pub default_store: Option<PathBuf>,
    /// The `[ui]` table.
    pub ui: UiConfig,
}

/// A configuration file that cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file cannot be read or written.
    #[error("{}: {source}", .path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The file does not parse or has an unknown key.
    #[error("{}: {source}", .path.display())]
    Format {
        /// The file.
        path: PathBuf,
        /// The cause; names the key.
        source: FormatError,
    },
    /// No rule of §4.5 found a store.
    #[error("no store found: run `noted init`, or name one with --store or NOTED_STORE")]
    NoStore,
}

impl StoreConfig {
    /// The configuration that `noted init` writes: the current schema, the given id and name,
    /// defaults elsewhere.
    pub fn new(id: ItemId, name: &str) -> StoreConfig {
        todo!()
    }

    /// Reads `noted.toml`. Unknown keys are errors that name the key.
    pub fn parse(bytes: &[u8]) -> Result<StoreConfig, FormatError> {
        todo!()
    }

    /// Writes `noted.toml`.
    pub fn to_bytes(&self) -> Vec<u8> {
        todo!()
    }
}

impl LocalConfig {
    /// The configuration of a new store on this device: the given device name, no remote.
    pub fn new(device: &str) -> LocalConfig {
        todo!()
    }

    /// Reads `local.toml`. Unknown keys are errors that name the key.
    pub fn parse(bytes: &[u8]) -> Result<LocalConfig, FormatError> {
        todo!()
    }

    /// Writes `local.toml`.
    pub fn to_bytes(&self) -> Vec<u8> {
        todo!()
    }

    /// Reads `<store>/.noted/local.toml`; a missing file gives `LocalConfig::new` with
    /// [`default_device`].
    pub fn load(store_dir: &Path) -> Result<LocalConfig, ConfigError> {
        todo!()
    }

    /// Writes `<store>/.noted/local.toml` atomically.
    pub fn save(&self, store_dir: &Path) -> Result<(), ConfigError> {
        todo!()
    }
}

impl UserConfig {
    /// Reads `config.toml`. Unknown keys are errors that name the key.
    pub fn parse(bytes: &[u8]) -> Result<UserConfig, FormatError> {
        todo!()
    }

    /// The place of the user-wide file: `<config dir>/noted/config.toml`.
    pub fn default_path() -> Option<PathBuf> {
        todo!()
    }

    /// Reads the user-wide file; a missing file gives the defaults.
    pub fn load() -> Result<UserConfig, ConfigError> {
        todo!()
    }
}

/// The nearest ancestor of `start` (itself included) that holds a `noted.toml`.
pub fn find_store(start: &Path) -> Option<PathBuf> {
    todo!()
}

/// Store discovery of §4.5: `flag` (`--store`), then `env` (`NOTED_STORE`), then
/// [`find_store`] from `cwd`, then `user.default_store`.
pub fn discover_store(
    flag: Option<&Path>,
    env: Option<&Path>,
    cwd: &Path,
    user: &UserConfig,
) -> Result<PathBuf, ConfigError> {
    todo!()
}

/// Whether to draw with ASCII only: `flag` (`--ascii`), then `local.ui`, then `user.ui`, then
/// false.
pub fn resolve_ascii(flag: bool, local: &LocalConfig, user: &UserConfig) -> bool {
    todo!()
}

/// The default device name: the host name, reduced to `[a-z0-9-]`.
pub fn default_device() -> String {
    todo!()
}

/// The name of the OS user, reduced to `[a-z0-9_-]`; `user` when it is not known.
pub fn os_user() -> String {
    todo!()
}

/// The actor name recorded in the journal and the event logs: `<OS user>@<device>`.
pub fn actor(device: &str) -> String {
    todo!()
}
