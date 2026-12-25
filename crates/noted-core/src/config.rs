//! Configuration: `noted.toml` (synced), `.noted/local.toml` (this device) and the user-wide
//! `config.toml`; store discovery and the precedence chain (§4.5).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::id::ItemId;
use crate::item::{FormatError, is_tag};
use crate::label::{BoardConfig, Color, LabelDef};
use crate::limits::{ARCHIVE_MAX_BYTES, AUTO_SYNC_INTERVAL};
use crate::path::DocPath;
use crate::workflow::{SIMPLE, decode, field_error, unknown_keys, utf8_text};

/// The highest store schema this code reads and writes.
pub const SCHEMA: u32 = 3;
/// Oldest schema this binary reads.
pub const MIN_SCHEMA: u32 = 1;
/// The name of the device-state directory inside a store.
pub const STATE_DIR: &str = ".noted";
/// The environment variable that names the store directory.
pub const ENV_STORE: &str = "NOTED_STORE";
/// The environment variable that names the server configuration file (§10.1).
pub const ENV_CONFIG: &str = "NOTED_CONFIG";

/// The file of the store configuration, at the top of a store.
const STORE_FILE: &str = "noted.toml";
/// The file of the device configuration, inside the state directory.
const LOCAL_FILE: &str = "local.toml";
/// The file of the user-wide configuration, inside `<config dir>/noted/`.
const USER_FILE: &str = "config.toml";

/// The content of `noted.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreConfig {
    /// Configured board columns.
    pub board: crate::label::BoardConfig,
    /// Label definitions keyed by name.
    pub labels: std::collections::BTreeMap<String, crate::label::LabelDef>,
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
    /// Whether the editor uses vim keys.
    pub vim: Option<bool>,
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

/// The serde shape of `noted.toml`; checked and converted by [`StoreConfig::parse`].
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStore {
    schema: u32,
    id: ItemId,
    name: String,
    #[serde(default)]
    todo: RawTodo,
    #[serde(default)]
    archive: RawArchive,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    board: Option<BoardConfig>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    labels: BTreeMap<String, LabelDef>,
}

#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawTodo {
    default_workflow: String,
}

impl Default for RawTodo {
    fn default() -> Self {
        RawTodo {
            default_workflow: SIMPLE.to_string(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawArchive {
    max_bytes: u64,
    command: Vec<String>,
}

impl Default for RawArchive {
    fn default() -> Self {
        RawArchive {
            max_bytes: ARCHIVE_MAX_BYTES,
            command: Vec::new(),
        }
    }
}

/// The serde shape of `.noted/local.toml`.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLocal {
    device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote: Option<RawRemote>,
    #[serde(default)]
    ui: RawUi,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRemote {
    url: String,
    #[serde(default = "default_auto_sync")]
    auto_sync: bool,
    #[serde(default = "default_interval")]
    interval: String,
    #[serde(default)]
    blobs: BlobPolicy,
}

fn default_auto_sync() -> bool {
    true
}

fn default_interval() -> String {
    format_interval(AUTO_SYNC_INTERVAL)
}

/// The serde shape of a `[ui]` table, in either config file.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawUi {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ascii: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vim: Option<bool>,
}

/// The serde shape of the user-wide `config.toml`; it is only read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawUser {
    #[serde(default)]
    default_store: Option<String>,
    #[serde(default)]
    ui: RawUi,
}

const STORE_KEYS: &[&str] = &["schema", "id", "name", "todo", "archive", "board", "labels"];
const TODO_KEYS: &[&str] = &["default_workflow"];
const ARCHIVE_KEYS: &[&str] = &["max_bytes", "command"];
const LOCAL_KEYS: &[&str] = &["device", "remote", "ui"];
const REMOTE_KEYS: &[&str] = &["url", "auto_sync", "interval", "blobs"];
const UI_KEYS: &[&str] = &["ascii", "vim"];
const USER_KEYS: &[&str] = &["default_store", "ui"];

impl StoreConfig {
    /// Whether these contents require schema 2.
    pub fn needs_schema_2(&self) -> bool {
        !self.board.columns.is_empty() || !self.labels.is_empty()
    }

    /// The initial schema 1 configuration, with the given id and name.
    pub fn new(id: ItemId, name: &str) -> StoreConfig {
        StoreConfig {
            board: Default::default(),
            labels: Default::default(),
            schema: MIN_SCHEMA,
            id,
            name: name.to_string(),
            todo: TodoConfig {
                default_workflow: SIMPLE.to_string(),
            },
            archive: ArchiveConfig {
                max_bytes: ARCHIVE_MAX_BYTES,
                command: Vec::new(),
            },
        }
    }

    /// Reads `noted.toml`. Unknown keys are errors that name the key.
    pub fn parse(bytes: &[u8]) -> Result<StoreConfig, FormatError> {
        let text = utf8_text(bytes)?;
        let table: toml::Table = decode(text)?;
        unknown_keys(&table, STORE_KEYS, "")?;
        check_sub(&table, "todo", TODO_KEYS)?;
        check_sub(&table, "archive", ARCHIVE_KEYS)?;
        check_board_and_labels(&table)?;
        let raw: RawStore = decode(text)?;
        if !(MIN_SCHEMA..=SCHEMA).contains(&raw.schema) {
            return Err(field_error(
                "schema",
                &format!(
                    "schema {} is not supported, this noted reads schemas {MIN_SCHEMA} to {SCHEMA}",
                    raw.schema
                ),
            ));
        }
        if DocPath::workflow(&raw.todo.default_workflow).is_err() {
            return Err(field_error(
                "todo.default_workflow",
                "must be a workflow slug, such as simple",
            ));
        }
        Ok(StoreConfig {
            board: raw.board.unwrap_or_default(),
            labels: raw.labels,
            schema: raw.schema,
            id: raw.id,
            name: raw.name,
            todo: TodoConfig {
                default_workflow: raw.todo.default_workflow,
            },
            archive: ArchiveConfig {
                max_bytes: raw.archive.max_bytes,
                command: raw.archive.command,
            },
        })
    }

    /// Writes `noted.toml`.
    pub fn to_bytes(&self) -> Vec<u8> {
        to_toml(&RawStore {
            board: (!self.board.columns.is_empty()).then(|| self.board.clone()),
            labels: self.labels.clone(),
            schema: self.schema,
            id: self.id,
            name: self.name.clone(),
            todo: RawTodo {
                default_workflow: self.todo.default_workflow.clone(),
            },
            archive: RawArchive {
                max_bytes: self.archive.max_bytes,
                command: self.archive.command.clone(),
            },
        })
    }
}

fn check_board_and_labels(table: &toml::Table) -> Result<(), FormatError> {
    if let Some(board) = table.get("board") {
        let board = board
            .as_table()
            .ok_or_else(|| field_error("board", "expected a table"))?;
        unknown_keys(board, &["columns"], "board")?;
        if let Some(columns) = board.get("columns") {
            let invalid =
                || field_error("board.columns", "expected a list of distinct label names");
            let mut seen = HashSet::new();
            for column in columns.as_array().ok_or_else(invalid)? {
                let name = column.as_str().filter(|s| is_tag(s)).ok_or_else(invalid)?;
                if !seen.insert(name) {
                    return Err(invalid());
                }
            }
        }
    }
    if let Some(labels) = table.get("labels") {
        for (name, def) in labels
            .as_table()
            .ok_or_else(|| field_error("labels", "expected a table"))?
        {
            let path = format!("labels.{name}");
            if !is_tag(name) {
                return Err(field_error(&path, "invalid label name"));
            }
            let def = def
                .as_table()
                .ok_or_else(|| field_error(&path, "expected a table"))?;
            unknown_keys(def, &["color", "description"], &path)?;
            if def
                .get("color")
                .is_some_and(|v| v.as_str().and_then(|s| s.parse::<Color>().ok()).is_none())
            {
                return Err(field_error(&format!("{path}.color"), "expected #rrggbb"));
            }
            if def.get("description").is_some_and(|v| {
                !v.as_str().is_some_and(|s| {
                    !s.contains(['\r', '\n'])
                        && s.chars().count() <= crate::limits::MAX_LABEL_DESCRIPTION_CHARS
                })
            }) {
                return Err(field_error(
                    &format!("{path}.description"),
                    "expected one line of at most 200 characters",
                ));
            }
        }
    }
    Ok(())
}

impl LocalConfig {
    /// The configuration of a new store on this device: the given device name, no remote.
    pub fn new(device: &str) -> LocalConfig {
        LocalConfig {
            device: device.to_string(),
            remote: None,
            ui: UiConfig::default(),
        }
    }

    /// Reads `local.toml`. Unknown keys are errors that name the key.
    pub fn parse(bytes: &[u8]) -> Result<LocalConfig, FormatError> {
        let text = utf8_text(bytes)?;
        let table: toml::Table = decode(text)?;
        unknown_keys(&table, LOCAL_KEYS, "")?;
        check_sub(&table, "remote", REMOTE_KEYS)?;
        check_sub(&table, "ui", UI_KEYS)?;
        let raw: RawLocal = decode(text)?;
        if raw.device.is_empty() {
            return Err(field_error("device", "must not be empty"));
        }
        let remote = raw.remote.map(remote_from).transpose()?;
        Ok(LocalConfig {
            device: raw.device,
            remote,
            ui: UiConfig {
                ascii: raw.ui.ascii,
                vim: raw.ui.vim,
            },
        })
    }

    /// Writes `local.toml`.
    pub fn to_bytes(&self) -> Vec<u8> {
        to_toml(&RawLocal {
            device: self.device.clone(),
            remote: self.remote.as_ref().map(|remote| RawRemote {
                url: remote.url.clone(),
                auto_sync: remote.auto_sync,
                interval: format_interval(remote.interval),
                blobs: remote.blobs,
            }),
            ui: RawUi {
                ascii: self.ui.ascii,
                vim: self.ui.vim,
            },
        })
    }

    /// Reads `<store>/.noted/local.toml`; a missing file gives `LocalConfig::new` with
    /// [`default_device`].
    pub fn load(store_dir: &Path) -> Result<LocalConfig, ConfigError> {
        let path = store_dir.join(STATE_DIR).join(LOCAL_FILE);
        match read_optional(&path)? {
            Some(bytes) => {
                LocalConfig::parse(&bytes).map_err(|source| ConfigError::Format { path, source })
            }
            None => Ok(LocalConfig::new(&default_device())),
        }
    }

    /// Writes `<store>/.noted/local.toml` atomically.
    pub fn save(&self, store_dir: &Path) -> Result<(), ConfigError> {
        let dir = store_dir.join(STATE_DIR);
        let path = dir.join(LOCAL_FILE);
        let format_error = |source| ConfigError::Format {
            path: path.clone(),
            source,
        };
        if self
            .remote
            .as_ref()
            .is_some_and(|remote| remote.interval.subsec_nanos() != 0)
        {
            return Err(format_error(field_error(
                "remote.interval",
                "must be a whole number of seconds",
            )));
        }
        let bytes = self.to_bytes();
        Self::parse(&bytes).map_err(format_error)?;
        let io_error = |source: io::Error| ConfigError::Io {
            path: path.clone(),
            source,
        };
        fs::create_dir_all(&dir).map_err(io_error)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(io_error)?;
        set_private(file.as_file()).map_err(io_error)?;
        file.write_all(&bytes).map_err(io_error)?;
        file.as_file().sync_all().map_err(io_error)?;
        file.persist(&path).map_err(|e| io_error(e.error))?;
        Ok(())
    }
}

impl UserConfig {
    /// Reads `config.toml`. Unknown keys are errors that name the key.
    pub fn parse(bytes: &[u8]) -> Result<UserConfig, FormatError> {
        let text = utf8_text(bytes)?;
        let table: toml::Table = decode(text)?;
        unknown_keys(&table, USER_KEYS, "")?;
        check_sub(&table, "ui", UI_KEYS)?;
        let raw: RawUser = decode(text)?;
        let default_store = match raw.default_store {
            Some(path) if path.is_empty() => {
                return Err(field_error("default_store", "must not be empty"));
            }
            Some(path) => Some(PathBuf::from(path)),
            None => None,
        };
        Ok(UserConfig {
            default_store,
            ui: UiConfig {
                ascii: raw.ui.ascii,
                vim: raw.ui.vim,
            },
        })
    }

    /// The place of the user-wide file: `<config dir>/noted/config.toml`.
    pub fn default_path() -> Option<PathBuf> {
        directories::BaseDirs::new().map(|dirs| dirs.config_dir().join("noted").join(USER_FILE))
    }

    /// Reads the user-wide file; a missing file gives the defaults.
    pub fn load() -> Result<UserConfig, ConfigError> {
        match UserConfig::default_path() {
            Some(path) => load_user_file(&path),
            None => Ok(UserConfig::default()),
        }
    }
}

/// Reads the user-wide file at `path`; a missing file gives the defaults.
fn load_user_file(path: &Path) -> Result<UserConfig, ConfigError> {
    match read_optional(path)? {
        Some(bytes) => UserConfig::parse(&bytes).map_err(|source| ConfigError::Format {
            path: path.to_path_buf(),
            source,
        }),
        None => Ok(UserConfig::default()),
    }
}

/// The nearest ancestor of `start` (itself included) with a regular file named exactly `noted.toml`.
pub fn find_store(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .map(|dir| {
            if dir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                dir
            }
        })
        .find(|dir| check_store_marker(dir).is_ok())
        .map(Path::to_path_buf)
}

/// Store discovery of §4.5: `flag` (`--store`), then `env` (`NOTED_STORE`), then
/// [`find_store`] from `cwd`, then `user.default_store`.
///
/// A directory selected by flag, environment or default must contain a regular file named
/// exactly `noted.toml`; otherwise discovery returns an error for that path.
/// Relative paths are resolved from `cwd`. An empty flag or environment value counts as not set.
pub fn discover_store(
    flag: Option<&Path>,
    env: Option<&Path>,
    cwd: &Path,
    user: &UserConfig,
) -> Result<PathBuf, ConfigError> {
    if let Some(dir) = flag.filter(|dir| !dir.as_os_str().is_empty()) {
        return named_store(&cwd.join(dir));
    }
    if let Some(dir) = env.filter(|dir| !dir.as_os_str().is_empty()) {
        return named_store(&cwd.join(dir));
    }
    if let Some(dir) = find_store(cwd) {
        return Ok(dir);
    }
    match user.default_store.as_deref() {
        Some(dir) => named_store(&cwd.join(dir)),
        None => Err(ConfigError::NoStore),
    }
}

/// Whether to draw with ASCII only: `flag` (`--ascii`), then `local.ui`, then `user.ui`, then
/// false.
pub fn resolve_ascii(flag: bool, local: &LocalConfig, user: &UserConfig) -> bool {
    flag || local.ui.ascii.or(user.ui.ascii).unwrap_or(false)
}

/// The default device name: the host name, reduced to `[a-z0-9-]`.
pub fn default_device() -> String {
    let host = whoami::hostname().unwrap_or_default();
    let name = device_name(&host);
    if name.is_empty() {
        "device".to_string()
    } else {
        name
    }
}

/// The name of the OS user, reduced to `[a-z0-9_-]`; `user` when it is not known.
pub fn os_user() -> String {
    let name = whoami::username().unwrap_or_default();
    let name = reduce(&name, &['_', '-']);
    if name.is_empty() {
        "user".to_string()
    } else {
        name
    }
}

/// The actor name recorded in the journal and the event logs: `<OS user>@<device>`.
pub fn actor(device: &str) -> String {
    format!("{}@{device}", os_user())
}

/// The short host name (the part before the first dot), reduced to `[a-z0-9-]`.
fn device_name(host: &str) -> String {
    reduce(host.split('.').next().unwrap_or_default(), &['-'])
}

/// Lower-cases `raw` and keeps ASCII letters and digits and the `extra` characters. White
/// space and dots become `-`; every other character is dropped.
fn reduce(raw: &str, extra: &[char]) -> String {
    let mut out = String::new();
    for c in raw.chars().map(|c| c.to_ascii_lowercase()) {
        if c.is_ascii_alphanumeric() || extra.contains(&c) {
            out.push(c);
        } else if (c.is_whitespace() || c == '.') && !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn named_store(dir: &Path) -> Result<PathBuf, ConfigError> {
    check_store_marker(dir).map_err(|source| ConfigError::Io {
        path: dir.join(STORE_FILE),
        source,
    })?;
    Ok(dir.to_path_buf())
}

fn check_store_marker(dir: &Path) -> io::Result<()> {
    // A lookup by path can match a differently spelled entry on a case-insensitive filesystem.
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name() == STORE_FILE {
            if entry.file_type()?.is_file() {
                return Ok(());
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file",
            ));
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

/// The file at `path`, or `None` when it does not exist.
fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, ConfigError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ConfigError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Makes a file readable by its owner only, on Unix.
fn set_private(file: &fs::File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

/// Converts the `[remote]` table of the file into [`RemoteConfig`].
fn remote_from(raw: RawRemote) -> Result<RemoteConfig, FormatError> {
    if raw.url.is_empty() {
        return Err(field_error("remote.url", "must not be empty"));
    }
    let interval = parse_interval(&raw.interval).ok_or_else(|| {
        field_error(
            "remote.interval",
            "use a whole number with s, m or h, such as 90s, 5m or 1h",
        )
    })?;
    Ok(RemoteConfig {
        url: raw.url,
        auto_sync: raw.auto_sync,
        interval,
        blobs: raw.blobs,
    })
}

/// Reads `90s`, `5m` or `1h`; `None` for anything else and for zero.
fn parse_interval(text: &str) -> Option<Duration> {
    let unit = text.chars().last()?;
    let number = text.strip_suffix(unit)?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u64 = number.parse().ok()?;
    let secs = match unit {
        's' => n,
        'm' => n.checked_mul(60)?,
        'h' => n.checked_mul(3600)?,
        _ => return None,
    };
    (secs > 0).then(|| Duration::from_secs(secs))
}

/// Writes a duration in the largest whole unit: `1h`, `5m` or `90s`.
fn format_interval(interval: Duration) -> String {
    let secs = interval.as_secs();
    if secs > 0 && secs.is_multiple_of(3600) {
        format!("{}h", secs / 3600)
    } else if secs > 0 && secs.is_multiple_of(60) {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

/// Serializes a config value with the spacing of §4.4. A value supplied by the caller outside
/// TOML's representable range (for example an integer larger than `i64::MAX`) has no bytes.
fn to_toml<T: Serialize>(value: &T) -> Vec<u8> {
    toml::to_string(value).unwrap_or_default().into_bytes()
}

/// [`unknown_keys`] for the table `name` of `table`, if there is one.
fn check_sub(table: &toml::Table, name: &str, known: &[&str]) -> Result<(), FormatError> {
    match table.get(name).and_then(toml::Value::as_table) {
        Some(sub) => unknown_keys(sub, known, name),
        None => Ok(()),
    }
}

/// Resolves vim mode from device and user settings.
pub fn resolve_vim(local: &LocalConfig, user: &UserConfig) -> bool {
    local.ui.vim.or(user.ui.vim).unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STORE_EXAMPLE: &str = "# noted.toml — synced\n";
    const LOCAL_EXAMPLE: &str = "# .noted/local.toml — this device only\n";

    fn design_example(marker: &str) -> &'static [u8] {
        let design = include_str!("../../../docs/DESIGN.md");
        let block = design
            .split("```toml\n")
            .skip(1)
            .find(|block| block.starts_with(marker))
            .expect("a TOML example with the specified marker");
        let (toml, _) = block.split_once("```").expect("a closing code fence");
        toml.as_bytes()
    }

    fn fixture(relative: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(relative)
    }

    fn error_text<T: std::fmt::Debug>(result: Result<T, FormatError>) -> String {
        result.expect_err("an error").to_string()
    }

    fn store_id() -> ItemId {
        "01M6DMBEVAF3CDF7Y8388PS6GG".parse().expect("a valid ULID")
    }

    /// A directory with a `noted.toml` in it, below `root`.
    fn make_store(root: &Path, relative: &str) -> PathBuf {
        let dir = root.join(relative);
        fs::create_dir_all(&dir).expect("a directory");
        fs::write(dir.join(STORE_FILE), "").expect("a file");
        dir
    }

    #[test]
    fn spec_store_example_parses() {
        let config = StoreConfig::parse(design_example(STORE_EXAMPLE)).expect("parses");
        assert_eq!(config.schema, 1);
        assert_eq!(
            config.id,
            "01JF3Z0000000000000000ST0R".parse().expect("a ULID")
        );
        assert_eq!(config.name, "Johannes' notes");
        assert_eq!(config.todo.default_workflow, "simple");
        assert_eq!(config.archive.max_bytes, 52_428_800);
        assert!(config.archive.command.is_empty());
    }

    #[test]
    fn columns_and_optional_label_fields_round_trip_with_schema_one_or_two() {
        let mut config = StoreConfig::new(store_id(), "example");
        assert!(!config.needs_schema_2());
        config.board.columns.push("column-only".into());
        assert!(config.needs_schema_2());
        config.board.columns.clear();
        config.labels.insert("empty".into(), LabelDef::default());
        assert!(config.needs_schema_2());
        config.labels.insert(
            "neutral".into(),
            LabelDef {
                color: None,
                description: Some("info".into()),
            },
        );
        config.labels.insert(
            "red".into(),
            LabelDef {
                color: Some("#FF0000".parse().unwrap()),
                description: None,
            },
        );
        config.board.columns = vec!["red".into(), "column-only".into()];
        for schema in [1, 2] {
            config.schema = schema;
            let text = String::from_utf8(config.to_bytes()).unwrap();
            assert!(text.ends_with("\n[board]\ncolumns = [\"red\", \"column-only\"]\n\n[labels.empty]\n\n[labels.neutral]\ndescription = \"info\"\n\n[labels.red]\ncolor = \"#ff0000\"\n"));
            assert_eq!(
                StoreConfig::parse(text.replace("#ff0000", "#FF0000").as_bytes()).unwrap(),
                config
            );
        }
        let defaults = crate::label::default_labels();
        let fixture =
            StoreConfig::parse(&fs::read(fixture("store-v12/noted.toml")).unwrap()).unwrap();
        assert_eq!(defaults.len(), 4);
        for name in crate::label::DEFAULT_COLUMNS {
            assert_eq!(
                defaults.iter().find(|(key, _)| key == name).unwrap().1,
                fixture.labels[name]
            );
        }
    }

    #[test]
    fn invalid_board_and_label_fields_report_their_paths() {
        let base = String::from_utf8(StoreConfig::new(store_id(), "test").to_bytes()).unwrap();
        let long = format!(
            "[labels.red]\ndescription = '{}'",
            "é".repeat(crate::limits::MAX_LABEL_DESCRIPTION_CHARS + 1)
        );
        for (extension, path) in [
            ("[board]\ncolumns='red'", "board.columns"),
            ("[board]\ncolumns=['red','red']", "board.columns"),
            ("[board]\ncolumns=['Bad']", "board.columns"),
            ("[board]\ncolumn=[]", "board.column"),
            ("[labels.Bad]", "labels.Bad"),
            ("[labels]\nred=1", "labels.red"),
            ("[labels.red]\ncolour='red'", "labels.red.colour"),
            ("[labels.red]\ncolor='#zzzzzz'", "labels.red.color"),
            ("[labels.red]\ndescription=1", "labels.red.description"),
            (
                "[labels.red]\ndescription=\"a\\nb\"",
                "labels.red.description",
            ),
            (&long, "labels.red.description"),
        ] {
            let result = StoreConfig::parse(format!("{base}\n{extension}").as_bytes());
            assert!(
                matches!(result, Err(FormatError::Field { key,.. }) if key == path),
                "{extension}"
            );
        }
    }

    #[test]
    fn device_vim_overrides_user_vim_and_defaults_to_on() {
        let local = LocalConfig::new("test");
        assert!(resolve_vim(&local, &UserConfig::default()));
        let user = UserConfig::parse(b"[ui]\nvim=false").unwrap();
        assert!(!resolve_vim(&local, &user));
        let local = LocalConfig::parse(b"device='test'\n[ui]\nvim=true").unwrap();
        assert!(resolve_vim(&local, &user));
        assert_eq!(local.to_bytes(), b"device = \"test\"\n\n[ui]\nvim = true\n");
        assert!(LocalConfig::parse(b"device='test'\n[ui]\nvim=1").is_err());
        assert!(UserConfig::parse(b"[ui]\nvim=1").is_err());
    }

    #[test]
    fn reading_config_does_not_apply_operation_count_limits() {
        let mut config = StoreConfig::new(store_id(), "test");
        config.schema = 2;
        for n in 0..=crate::limits::MAX_LABELS {
            config
                .labels
                .insert(format!("label-{n}"), LabelDef::default());
        }
        config.board.columns = (0..=crate::limits::MAX_BOARD_COLUMNS)
            .map(|n| format!("column-{n}"))
            .collect();
        assert_eq!(StoreConfig::parse(&config.to_bytes()).unwrap(), config);
    }

    #[test]
    fn store_config_rejects_an_invalid_id() {
        let error = error_text(StoreConfig::parse(
            b"schema = 1\nid = \"01JF3Z0000000000000000STOR\"\nname = \"Example\"\n",
        ));
        assert!(error.contains("invalid id"), "{error}");
    }

    #[test]
    fn store_config_with_archiver_command_round_trips() {
        let text = "schema = 1\nid = \"01M6DMBEVAF3CDF7Y8388PS6GG\"\nname = \"n\"\n\
                    [archive]\ncommand = [\"monolith\", \"-I\", \"{url}\", \"-o\", \"{out}\"]\n";
        let config = StoreConfig::parse(text.as_bytes()).expect("parses");
        assert_eq!(config.archive.command.len(), 5);
        assert_eq!(config.todo.default_workflow, "simple");
        let again = StoreConfig::parse(&config.to_bytes()).expect("parses again");
        assert_eq!(again, config);
    }

    #[test]
    fn store_config_new_round_trips_and_matches_the_fixture_spacing() {
        let config = StoreConfig::new(store_id(), "Cluster notes");
        assert_eq!(StoreConfig::parse(&config.to_bytes()), Ok(config.clone()));
        let fixture_bytes = fs::read(fixture("store-basic/noted.toml")).expect("the fixture");
        assert_eq!(config.to_bytes(), fixture_bytes);
        let parsed = StoreConfig::parse(&fixture_bytes).expect("parses");
        assert_eq!(parsed, config);
        assert_eq!(parsed.to_bytes(), fixture_bytes);
    }

    #[test]
    fn store_config_rejects_unknown_keys_by_name() {
        let top = error_text(StoreConfig::parse(b"schema = 1\ncolour = \"red\"\n"));
        assert!(top.contains("colour"), "{top}");
        let text = "schema = 1\nid = \"01M6DMBEVAF3CDF7Y8388PS6GG\"\nname = \"n\"\n\
                    [todo]\nestimate_hours = 3\n";
        let nested = error_text(StoreConfig::parse(text.as_bytes()));
        assert!(nested.contains("todo.estimate_hours"), "{nested}");
    }

    #[test]
    fn store_config_rejects_other_schemas_and_bad_workflow_slugs() {
        let schema = error_text(StoreConfig::parse(
            b"schema = 4\nid = \"01M6DMBEVAF3CDF7Y8388PS6GG\"\nname = \"n\"\n",
        ));
        assert!(schema.contains("schema"), "{schema}");
        assert!(schema.contains("reads schemas 1 to 3"), "{schema}");
        let slug = error_text(StoreConfig::parse(
            b"schema = 1\nid = \"01M6DMBEVAF3CDF7Y8388PS6GG\"\nname = \"n\"\n\
              [todo]\ndefault_workflow = \"New User\"\n",
        ));
        assert!(slug.contains("todo.default_workflow"), "{slug}");
    }

    #[test]
    fn store_config_reports_a_missing_name_and_a_syntax_error_with_its_line() {
        let missing = error_text(StoreConfig::parse(
            b"schema = 1\nid = \"01M6DMBEVAF3CDF7Y8388PS6GG\"\n",
        ));
        assert!(missing.contains("name"), "{missing}");
        let broken = StoreConfig::parse(b"schema = 1\nname = \"n\n\nid = 3\n");
        assert!(
            matches!(broken, Err(FormatError::Toml { line: Some(2), .. })),
            "{broken:?}"
        );
    }

    #[test]
    fn ui_vim_is_optional_in_both_config_files() {
        for value in [None, Some(false), Some(true)] {
            let ui = value
                .map(|vim| format!("[ui]\nvim = {vim}\n"))
                .unwrap_or_default();
            assert_eq!(UserConfig::parse(ui.as_bytes()).unwrap().ui.vim, value);
            let bytes = format!("device = \"fixture\"\n{ui}");
            let local = LocalConfig::parse(bytes.as_bytes()).unwrap();
            assert_eq!(local.ui.vim, value);
            assert_eq!(LocalConfig::parse(&local.to_bytes()).unwrap(), local);
        }
    }

    #[test]
    fn spec_local_example_parses() {
        let config = LocalConfig::parse(design_example(LOCAL_EXAMPLE)).expect("parses");
        assert_eq!(config.device, "laptop");
        assert_eq!(config.ui.ascii, Some(false));
        let remote = config.remote.expect("a remote");
        assert_eq!(remote.url, "https://notes.example.org");
        assert!(remote.auto_sync);
        assert_eq!(remote.interval, Duration::from_secs(300));
        assert_eq!(remote.blobs, BlobPolicy::Eager);
    }

    #[test]
    fn local_config_reads_intervals_and_policies() {
        let text = "device = \"d\"\n[remote]\nurl = \"u\"\ninterval = \"90s\"\nblobs = \"lazy\"\n";
        let remote = LocalConfig::parse(text.as_bytes())
            .expect("parses")
            .remote
            .expect("a remote");
        assert_eq!(remote.interval, Duration::from_secs(90));
        assert_eq!(remote.blobs, BlobPolicy::Lazy);
        assert!(remote.auto_sync, "auto_sync defaults to true");
        let hour = "device = \"d\"\n[remote]\nurl = \"u\"\ninterval = \"1h\"\n";
        let remote = LocalConfig::parse(hour.as_bytes()).expect("parses").remote;
        assert_eq!(remote.map(|r| r.interval), Some(Duration::from_secs(3600)));
    }

    #[test]
    fn local_config_rejects_bad_intervals_and_empty_devices() {
        for interval in [
            "5 minutes",
            "0s",
            "10",
            "5d",
            "s",
            "-5m",
            "99999999999999999999h",
        ] {
            let text =
                format!("device = \"d\"\n[remote]\nurl = \"u\"\ninterval = \"{interval}\"\n");
            let err = error_text(LocalConfig::parse(text.as_bytes()));
            assert!(err.contains("remote.interval"), "{interval}: {err}");
        }
        let empty = error_text(LocalConfig::parse(b"device = \"\"\n"));
        assert!(empty.contains("device"), "{empty}");
    }

    #[test]
    fn local_config_rejects_unknown_keys_in_each_table() {
        let top = error_text(LocalConfig::parse(b"device = \"d\"\ncolour = 1\n"));
        assert!(top.contains("colour"), "{top}");
        let remote = "device = \"d\"\n[remote]\nurl = \"u\"\nretries = 3\n";
        let err = error_text(LocalConfig::parse(remote.as_bytes()));
        assert!(err.contains("remote.retries"), "{err}");
        let token = "device = \"d\"\n[remote]\nurl = \"u\"\ntoken = \"fake-token-for-tests\"\n";
        assert!(error_text(LocalConfig::parse(token.as_bytes())).contains("remote.token"));
        let ui = "device = \"d\"\n[ui]\nblink = true\n";
        let err = error_text(LocalConfig::parse(ui.as_bytes()));
        assert!(err.contains("ui.blink"), "{err}");
    }

    #[test]
    fn local_config_round_trips_with_and_without_remote() {
        let local = LocalConfig::new("laptop");
        assert_eq!(LocalConfig::parse(&local.to_bytes()), Ok(local.clone()));
        let with_remote = LocalConfig {
            device: "laptop".to_string(),
            remote: Some(RemoteConfig {
                url: "https://notes.example.org".to_string(),
                auto_sync: false,
                interval: Duration::from_secs(90),
                blobs: BlobPolicy::Lazy,
            }),
            ui: UiConfig {
                ascii: Some(true),
                vim: None,
            },
        };
        assert_eq!(LocalConfig::parse(&with_remote.to_bytes()), Ok(with_remote));
    }

    #[test]
    fn local_config_writes_the_spacing_of_item_files() {
        let local = LocalConfig {
            device: "laptop".to_string(),
            remote: Some(RemoteConfig {
                url: "https://notes.example.org".to_string(),
                auto_sync: true,
                interval: Duration::from_secs(300),
                blobs: BlobPolicy::Eager,
            }),
            ui: UiConfig {
                ascii: Some(false),
                vim: None,
            },
        };
        let expected = "device = \"laptop\"\n\n[remote]\nurl = \"https://notes.example.org\"\n\
                        auto_sync = true\ninterval = \"5m\"\nblobs = \"eager\"\n\n[ui]\nascii = false\n";
        assert_eq!(
            String::from_utf8(local.to_bytes()).expect("UTF-8"),
            expected
        );
    }

    #[test]
    fn local_config_load_of_a_missing_file_gives_the_defaults() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let local = LocalConfig::load(dir.path()).expect("loads");
        assert_eq!(local.remote, None);
        assert_eq!(local.ui, UiConfig::default());
        assert!(!local.device.is_empty());
    }

    #[test]
    fn local_config_load_names_the_file_and_the_key() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        fs::create_dir_all(dir.path().join(STATE_DIR)).expect("a directory");
        fs::write(
            dir.path().join(STATE_DIR).join(LOCAL_FILE),
            "device = \"d\"\n[ui]\nblink = true\n",
        )
        .expect("a file");
        match LocalConfig::load(dir.path()) {
            Err(ConfigError::Format { path, source }) => {
                assert!(path.ends_with(Path::new(STATE_DIR).join(LOCAL_FILE)));
                assert!(source.to_string().contains("ui.blink"), "{source}");
                let text = ConfigError::Format { path, source }.to_string();
                assert!(
                    text.contains("local.toml") && text.contains("ui.blink"),
                    "{text}"
                );
            }
            other => panic!("expected a format error, got {other:?}"),
        }
    }

    #[test]
    fn local_config_save_then_load_gives_the_same_value() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let first = LocalConfig::new("laptop");
        first.save(dir.path()).expect("saves");
        assert_eq!(LocalConfig::load(dir.path()).expect("loads"), first);
        let second = LocalConfig::new("desktop");
        second.save(dir.path()).expect("saves over the old file");
        assert_eq!(LocalConfig::load(dir.path()).expect("loads"), second);
        let names: Vec<_> = fs::read_dir(dir.path().join(STATE_DIR))
            .expect("the state directory")
            .map(|e| e.expect("an entry").file_name())
            .collect();
        assert_eq!(
            names,
            vec![std::ffi::OsString::from(LOCAL_FILE)],
            "no temporary file left"
        );
    }

    #[test]
    fn local_config_save_preserves_the_previous_file_on_validation_failure() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let saved = LocalConfig::parse(design_example(LOCAL_EXAMPLE)).expect("valid local config");
        saved.save(dir.path()).expect("saves");
        let mut invalid = saved.clone();
        invalid.remote.as_mut().expect("a remote").interval = Duration::from_millis(1500);
        assert!(matches!(
            invalid.save(dir.path()),
            Err(ConfigError::Format { .. })
        ));
        assert_eq!(LocalConfig::load(dir.path()).expect("loads"), saved);
    }

    #[cfg(unix)]
    #[test]
    fn local_config_save_makes_the_file_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("a temporary directory");
        let local = LocalConfig::parse(design_example(LOCAL_EXAMPLE)).expect("valid local config");
        local.save(dir.path()).expect("saves");
        let mode = fs::metadata(dir.path().join(STATE_DIR).join(LOCAL_FILE))
            .expect("the file")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn local_config_rejects_bytes_that_are_not_utf8() {
        assert_eq!(
            LocalConfig::parse(&[0xff, 0xfe, b'a']),
            Err(FormatError::NotUtf8)
        );
    }

    #[test]
    fn a_byte_order_mark_and_crlf_are_accepted() {
        let text = "device = \"laptop\"\r\n\r\n[ui]\r\nascii = true\r\n";
        let mut bytes = "\u{feff}".as_bytes().to_vec();
        bytes.extend_from_slice(text.as_bytes());
        let config = LocalConfig::parse(&bytes).expect("parses");
        assert_eq!(config.device, "laptop");
        assert_eq!(config.ui.ascii, Some(true));
    }

    #[test]
    fn user_config_parses_literals() {
        let config = UserConfig::parse(b"default_store = \"/srv/notes\"\n[ui]\nascii = true\n")
            .expect("parses");
        assert_eq!(config.default_store, Some(PathBuf::from("/srv/notes")));
        assert_eq!(config.ui.ascii, Some(true));
        assert_eq!(
            UserConfig::parse(b"").expect("parses"),
            UserConfig::default()
        );
    }

    #[test]
    fn user_config_rejects_unknown_and_empty_values() {
        let top = error_text(UserConfig::parse(b"default_stor = \"/srv/notes\"\n"));
        assert!(top.contains("default_stor"), "{top}");
        let ui = error_text(UserConfig::parse(b"[ui]\ncolour = true\n"));
        assert!(ui.contains("ui.colour"), "{ui}");
        let empty = error_text(UserConfig::parse(b"default_store = \"\"\n"));
        assert!(empty.contains("default_store"), "{empty}");
    }

    #[test]
    fn user_config_load_of_a_missing_file_gives_the_defaults() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("noted").join(USER_FILE);
        assert_eq!(load_user_file(&path).expect("loads"), UserConfig::default());
    }

    #[test]
    fn user_config_load_names_the_file_and_the_key() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join(USER_FILE);
        fs::write(&path, "[ui]\nblink = true\n").expect("a file");
        match load_user_file(&path) {
            Err(err @ ConfigError::Format { .. }) => {
                let text = err.to_string();
                assert!(
                    text.contains(USER_FILE) && text.contains("ui.blink"),
                    "{text}"
                );
            }
            other => panic!("expected a format error, got {other:?}"),
        }
    }

    #[test]
    fn user_config_default_path_has_the_shape_of_the_design() {
        if let Some(path) = UserConfig::default_path() {
            assert!(path.ends_with(Path::new("noted").join(USER_FILE)));
        }
    }

    #[test]
    fn device_name_keeps_the_short_host_name_in_lower_case() {
        assert_eq!(device_name("MacBook-Pro.local"), "macbook-pro");
        assert_eq!(device_name("laptop"), "laptop");
        assert_eq!(device_name(""), "");
        assert_eq!(device_name("Pêche Phone"), "pche-phone");
        assert_eq!(device_name("  .local"), "");
    }

    #[test]
    fn os_user_names_keep_underscores_and_dashes_and_turn_dots_into_dashes() {
        assert_eq!(reduce("Example.User", &['_', '-']), "example-user");
        assert_eq!(reduce("jo_hn-1", &['_', '-']), "jo_hn-1");
        assert_eq!(reduce("Ärger User", &['_', '-']), "rger-user");
        assert_eq!(reduce("", &['_', '-']), "");
    }

    #[test]
    fn default_device_and_os_user_have_the_allowed_shape() {
        let device = default_device();
        assert!(!device.is_empty());
        assert!(
            device
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        );
        let user = os_user();
        assert!(!user.is_empty());
        assert!(
            user.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        );
    }

    #[test]
    fn actor_joins_the_user_and_the_device() {
        let name = actor("laptop");
        assert!(name.ends_with("@laptop"));
    }

    #[test]
    fn find_store_finds_the_nearest_ancestor_including_the_start() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let outer = make_store(root.path(), "outer");
        let inner = make_store(root.path(), "outer/inner");
        let deep = root.path().join("outer/inner/a/b");
        fs::create_dir_all(&deep).expect("a directory");
        assert_eq!(find_store(&deep), Some(inner.clone()));
        assert_eq!(find_store(&inner.join(STORE_FILE)), Some(inner.clone()));
        assert_eq!(find_store(&inner), Some(inner));
        assert_eq!(find_store(&outer.join("plain")), Some(outer.clone()));
        assert_eq!(find_store(&outer), Some(outer));
    }

    #[test]
    fn find_store_skips_a_nested_wrong_case_marker() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let outer = make_store(root.path(), "outer");
        let inner = outer.join("inner");
        fs::create_dir_all(inner.join("deep")).expect("nested directories");
        fs::write(inner.join("NOTED.TOML"), "").expect("a wrong-case marker");

        assert_eq!(find_store(&inner.join("deep")), Some(outer.clone()));
        assert_eq!(
            discover_store(None, None, &inner, &UserConfig::default()).expect("found"),
            outer
        );
        assert!(!outer.join(STATE_DIR).exists());
        assert!(!inner.join(STATE_DIR).exists());
    }

    #[test]
    fn explicit_choices_reject_a_wrong_case_marker_without_falling_back() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let exact = make_store(root.path(), "exact");
        let wrong = root.path().join("wrong");
        fs::create_dir(&wrong).expect("a directory");
        fs::write(wrong.join("NOTED.TOML"), "").expect("a wrong-case marker");
        let user = UserConfig {
            default_store: Some(PathBuf::from("wrong")),
            ..UserConfig::default()
        };

        for result in [
            discover_store(Some(&wrong), Some(&exact), &exact, &user),
            discover_store(None, Some(&wrong), &exact, &user),
            discover_store(None, None, root.path(), &user),
        ] {
            assert!(
                matches!(&result, Err(ConfigError::Io { path, source })
                    if path == &wrong.join(STORE_FILE) && source.kind() == io::ErrorKind::NotFound),
                "{result:?}"
            );
        }
    }

    #[test]
    fn discovery_rejects_a_directory_as_the_marker() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let outer = make_store(root.path(), "outer");
        let inner = outer.join("inner");
        let marker = inner.join(STORE_FILE);
        fs::create_dir_all(&marker).expect("a directory at the marker path");

        assert_eq!(find_store(&inner), Some(outer.clone()));
        let named = discover_store(Some(&inner), None, &outer, &UserConfig::default());
        assert!(
            matches!(&named, Err(ConfigError::Io { path, source })
                if path == &marker && source.kind() == io::ErrorKind::InvalidInput),
            "{named:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn discovery_rejects_a_symlink_marker_and_accepts_a_symlink_root() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().expect("a temporary directory");
        let outer = make_store(root.path(), "outer");
        let inner = outer.join("inner");
        fs::create_dir(&inner).expect("a directory");
        let marker = inner.join(STORE_FILE);
        symlink(outer.join(STORE_FILE), &marker).expect("a symlink marker");
        let alias = root.path().join("alias");
        symlink(&outer, &alias).expect("a symlink root");

        assert_eq!(find_store(&inner), Some(outer.clone()));
        let named = discover_store(Some(&inner), None, &outer, &UserConfig::default());
        assert!(
            matches!(&named, Err(ConfigError::Io { path, source })
                if path == &marker && source.kind() == io::ErrorKind::InvalidInput),
            "{named:?}"
        );
        assert_eq!(find_store(&alias), Some(alias.clone()));
        assert_eq!(
            discover_store(Some(&alias), None, root.path(), &UserConfig::default()).expect("found"),
            alias
        );
    }

    #[test]
    fn find_store_is_none_without_a_store_above() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let loose = root.path().join("loose");
        fs::create_dir_all(&loose).expect("a directory");
        assert_eq!(
            find_store(&loose).filter(|p| p.starts_with(root.path())),
            None
        );
    }

    #[test]
    fn the_flag_wins_over_the_environment_and_the_ancestor_search() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let flag = make_store(root.path(), "flag");
        let env = make_store(root.path(), "env");
        let outer = make_store(root.path(), "outer");
        let user = UserConfig {
            default_store: Some(make_store(root.path(), "default")),
            ..UserConfig::default()
        };
        let found = discover_store(Some(&flag), Some(&env), &outer.join("x"), &user);
        assert_eq!(found.expect("found"), flag);
    }

    #[test]
    fn the_environment_wins_over_the_ancestor_search() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let env = make_store(root.path(), "env");
        let outer = make_store(root.path(), "outer");
        let found = discover_store(
            None,
            Some(Path::new("../env")),
            &outer,
            &UserConfig::default(),
        );
        assert_eq!(
            found.expect("found").canonicalize().unwrap(),
            env.canonicalize().unwrap()
        );
    }

    #[test]
    fn the_ancestor_search_comes_before_the_default_store() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let outer = make_store(root.path(), "outer");
        let default = make_store(root.path(), "default");
        let user = UserConfig {
            default_store: Some(default),
            ..UserConfig::default()
        };
        let found = discover_store(None, None, &outer.join("sub"), &user);
        assert_eq!(found.expect("found"), outer);
    }

    #[test]
    fn the_default_store_is_used_last() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let default = make_store(root.path(), "default");
        let loose = root.path().join("loose");
        fs::create_dir_all(&loose).expect("a directory");
        let user = UserConfig {
            default_store: Some(default.clone()),
            ..UserConfig::default()
        };
        assert_eq!(
            discover_store(None, None, &loose, &user).expect("found"),
            default
        );
    }

    #[test]
    fn nothing_found_is_no_store() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let loose = root.path().join("loose");
        fs::create_dir_all(&loose).expect("a directory");
        let result = discover_store(None, None, &loose, &UserConfig::default());
        assert!(matches!(result, Err(ConfigError::NoStore)), "{result:?}");
    }

    #[test]
    fn a_flag_or_environment_value_without_a_store_is_an_error_not_a_fallback() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let outer = make_store(root.path(), "outer");
        let loose = root.path().join("loose");
        fs::create_dir_all(&loose).expect("a directory");
        let by_flag = discover_store(Some(&loose), None, &outer, &UserConfig::default());
        assert!(
            matches!(by_flag, Err(ConfigError::Io { .. })),
            "{by_flag:?}"
        );
        let by_env = discover_store(None, Some(&loose), &outer, &UserConfig::default());
        assert!(matches!(by_env, Err(ConfigError::Io { .. })), "{by_env:?}");
    }

    #[test]
    fn an_empty_flag_or_environment_value_counts_as_not_set() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let outer = make_store(root.path(), "outer");
        let found = discover_store(
            Some(Path::new("")),
            Some(Path::new("")),
            &outer,
            &UserConfig::default(),
        );
        assert_eq!(found.expect("found"), outer);
    }

    #[test]
    fn a_default_store_without_a_store_is_an_error() {
        let root = tempfile::tempdir().expect("a temporary directory");
        let loose = root.path().join("loose");
        fs::create_dir_all(&loose).expect("a directory");
        let user = UserConfig {
            default_store: Some(loose),
            ..UserConfig::default()
        };
        let result = discover_store(None, None, root.path(), &user);
        assert!(matches!(result, Err(ConfigError::Io { .. })), "{result:?}");
    }

    #[test]
    fn the_store_of_the_fixture_is_found_from_a_nested_directory_without_writing() {
        let basic = fixture("store-basic");
        let found = find_store(&basic.join("items")).expect("a store");
        assert_eq!(
            fs::canonicalize(found).expect("a path"),
            fs::canonicalize(&basic).expect("a path")
        );
    }

    #[test]
    fn resolve_ascii_follows_the_precedence_chain() {
        let local = |ascii| LocalConfig {
            ui: UiConfig { ascii, vim: None },
            ..LocalConfig::new("laptop")
        };
        let user = |ascii| UserConfig {
            ui: UiConfig { ascii, vim: None },
            ..UserConfig::default()
        };
        assert!(resolve_ascii(true, &local(Some(false)), &user(Some(false))));
        assert!(resolve_ascii(false, &local(Some(true)), &user(Some(false))));
        assert!(!resolve_ascii(
            false,
            &local(Some(false)),
            &user(Some(true))
        ));
        assert!(resolve_ascii(false, &local(None), &user(Some(true))));
        assert!(!resolve_ascii(false, &local(None), &user(None)));
    }

    #[test]
    fn the_store_fixtures_parse_and_the_store_config_is_written_as_it_is_stored() {
        for relative in ["store-basic/noted.toml", "store-damaged/noted.toml"] {
            let bytes = fs::read(fixture(relative)).expect("the fixture");
            let config = StoreConfig::parse(&bytes).expect("parses");
            assert_eq!(config.schema, 1, "{relative}");
            assert_eq!(config.todo.default_workflow, SIMPLE, "{relative}");
            assert_eq!(config.archive.max_bytes, ARCHIVE_MAX_BYTES, "{relative}");
            assert_eq!(config.to_bytes(), bytes, "{relative}");
        }
        let basic =
            StoreConfig::parse(&fs::read(fixture("store-basic/noted.toml")).expect("fixture"))
                .expect("parses");
        assert_eq!(basic.name, "Cluster notes");
        assert_eq!(basic.id, store_id());
        let damaged = fs::read(fixture("store-damaged/noted.toml")).expect("the fixture");
        assert_eq!(
            StoreConfig::parse(&damaged).expect("parses").name,
            "Damaged store"
        );
    }
}
