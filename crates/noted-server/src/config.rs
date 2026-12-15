//! The server configuration file, by default `<store>/.noted/server.toml` (§10.1).

// Stub of WP-00: WP-30 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::path::{Path, PathBuf};

use noted_core::FormatError;
use noted_core::config::ConfigError;
use serde::{Deserialize, Serialize};

/// The bind address when neither `--bind` nor the file names one.
pub const DEFAULT_BIND: &str = "127.0.0.1:7890";
/// The name of the file inside `.noted/`.
pub const FILE_NAME: &str = "server.toml";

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
    /// Let the archiver fetch from loopback and private addresses. Default: false.
    #[serde(default)]
    pub allow_private: bool,
}

impl ServerConfig {
    /// Reads the file. Unknown keys are errors that name the key.
    pub fn parse(bytes: &[u8]) -> Result<ServerConfig, FormatError> {
        todo!()
    }

    /// Writes the file.
    pub fn to_bytes(&self) -> Vec<u8> {
        todo!()
    }

    /// Reads `path`; a missing file gives the defaults (no users, no tokens).
    pub fn load(path: &Path) -> Result<ServerConfig, ConfigError> {
        todo!()
    }

    /// Writes `path` atomically with mode 0600.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        todo!()
    }
}

/// The configuration file to use: `flag` (`--config`), else `env` (`NOTED_CONFIG`), else
/// `<store>/.noted/server.toml`.
pub fn resolve_path(flag: Option<&Path>, env: Option<&Path>, store_dir: &Path) -> PathBuf {
    todo!()
}
