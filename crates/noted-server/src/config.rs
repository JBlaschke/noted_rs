//! The server configuration file, by default `<store>/.noted/server.toml` (§10.1).

use std::path::{Path, PathBuf};
use std::{fs::File, io};

use noted_core::FormatError;
use noted_core::config::ConfigError;
use serde::{Deserialize, Serialize};

/// The bind address when neither `--bind` nor the file names one.
pub const DEFAULT_BIND: &str = "127.0.0.1:7890";
/// The name of the file inside `.noted/`.
pub const FILE_NAME: &str = "server.toml";

// Never lock the data file itself: atomic replacement changes its inode.
fn open_lock(path: &Path) -> io::Result<File> {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(name)
}

/// Serializes a configuration read/modify/save until the returned file is dropped.
pub fn lock_config(path: &Path) -> io::Result<File> {
    let file = open_lock(path)?;
    fs4::FileExt::lock(&file)?;
    Ok(file)
}

pub(crate) fn own_sessions(path: &Path) -> anyhow::Result<File> {
    let file = open_lock(path)?;
    match fs4::FileExt::try_lock(&file) {
        Ok(()) => Ok(file),
        Err(fs4::TryLockError::WouldBlock) => anyhow::bail!(
            "another server owns this store's web sessions; stop it or choose a different store"
        ),
        Err(e) => Err(e.into()),
    }
}

/// The content of the server configuration file. Unknown keys are rejected.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// The address to bind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind: Option<String>,
    /// The public URL; turns on `Secure` cookies and adds its host to the allowed hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Extra `Host` names (reverse proxy, tunnel).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_hosts: Vec<String>,
    /// The people who may sign in to the dashboard.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub users: Vec<UserEntry>,
    /// The API tokens of sync clients.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tokens: Vec<TokenEntry>,
    /// The `[archive]` table.
    #[serde(default)]
    pub archive: ArchiveSection,
}

/// One `[[users]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserEntry {
    /// The sign-in name; also the actor name of this user's changes.
    pub name: String,
    /// The argon2id hash in PHC form, from `noted server hash-password`.
    pub password_hash: String,
}

/// One `[[tokens]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenEntry {
    /// The name of the token; also the actor name of changes made with it.
    pub name: String,
    /// The SHA-256 of the token, 64 lower-case hex digits.
    pub sha256: String,
}

/// The `[archive]` table.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveSection {
    /// Host-owned ceiling on each dashboard archive's total download (default 50 MiB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    /// Let the archiver fetch from loopback and private addresses. Default: false.
    #[serde(default)]
    pub allow_private: bool,
}

impl ServerConfig {
    /// Reads the file. Unknown keys are errors that name the key.
    pub fn parse(bytes: &[u8]) -> Result<ServerConfig, FormatError> {
        let text = std::str::from_utf8(bytes).map_err(|_| FormatError::NotUtf8)?;
        let config: Self = toml::from_str(text).map_err(|e: toml::de::Error| {
            // Never include the TOML source line (it may contain a credential).
            let message = e
                .message()
                .strip_prefix("unknown field `")
                .and_then(|s| s.split_once('`'))
                .map(|(key, _)| format!("unknown field `{key}`"))
                .unwrap_or_else(|| "invalid server configuration".into());
            FormatError::Toml {
                message,
                line: e.span().map(|s| {
                    text.as_bytes()[..s.start]
                        .iter()
                        .filter(|&&b| b == b'\n')
                        .count()
                        + 1
                }),
            }
        })?;
        config.validate()?;
        Ok(config)
    }

    pub(crate) fn validate(&self) -> Result<(), FormatError> {
        let invalid = |key: &str, reason: &str| FormatError::Field {
            key: key.into(),
            reason: reason.into(),
        };
        let mut names = std::collections::HashSet::new();
        for user in &self.users {
            if user.name.trim().is_empty() || !names.insert(&user.name) {
                return Err(invalid("users.name", "expected a unique, nonempty name"));
            }
            if crate::auth::supported_hash(&user.password_hash).is_none() {
                return Err(invalid(
                    "users.password_hash",
                    "use `noted server hash-password` to generate an argon2id hash",
                ));
            }
        }
        names.clear();
        for token in &self.tokens {
            if token.name.trim().is_empty() || !names.insert(&token.name) {
                return Err(invalid("tokens.name", "expected a unique, nonempty name"));
            }
            if token.sha256.parse::<noted_core::Hash>().is_err() {
                return Err(invalid("tokens.sha256", "expected a SHA-256 hash"));
            }
        }
        Ok(())
    }

    /// Writes the file.
    pub fn to_bytes(&self) -> Vec<u8> {
        toml::to_string_pretty(self)
            .expect("server configuration is TOML representable")
            .into_bytes()
    }

    /// Reads `path`; a missing file gives the defaults (no users, no tokens).
    pub fn load(path: &Path) -> Result<ServerConfig, ConfigError> {
        match std::fs::read(path) {
            Ok(bytes) => Self::parse(&bytes).map_err(|source| ConfigError::Format {
                path: path.into(),
                source,
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !path.is_symlink() => {
                Ok(Self::default())
            }
            Err(source) => Err(ConfigError::Io {
                path: path.into(),
                source,
            }),
        }
    }

    /// Writes `path` atomically with mode 0600.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        self.validate().map_err(|source| ConfigError::Format {
            path: path.into(),
            source,
        })?;
        noted_core::store::fsio::write_atomic(path, &self.to_bytes()).map_err(|source| {
            ConfigError::Io {
                path: path.into(),
                source,
            }
        })
    }
}

/// The configuration file to use: `flag` (`--config`), else `env` (`NOTED_CONFIG`), else
/// `<store>/.noted/server.toml`.
pub fn resolve_path(flag: Option<&Path>, env: Option<&Path>, store_dir: &Path) -> PathBuf {
    flag.or(env)
        .map(Path::to_owned)
        .unwrap_or_else(|| store_dir.join(".noted").join(FILE_NAME))
}
