//! The archiver of `noted`: fetch a web resource, make it one self-contained file and store
//! it as a blob (D16, `docs/DESIGN.md` §5.6 and §8).
//!
//! Everything here is blocking (D19).

#![forbid(unsafe_code)]
// Stub of WP-00: WP-51 implements this crate and removes this attribute.
#![allow(unused_variables, dead_code)]

pub mod fetch;
pub mod guard;
pub mod inline;

use std::time::Duration;

use noted_core::config::ArchiveConfig;
use noted_core::{Hash, Store, StoreError, limits};

pub use fetch::{Fetch, FetchRequest, FetchResponse, HttpFetcher};

/// How to archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveOptions {
    /// The most that one archive may download, page and assets together.
    pub max_bytes: u64,
    /// The time allowed for one archive, including its assets or the external command.
    pub timeout: Duration,
    /// Allow loopback, private, link-local and unique-local addresses.
    pub allow_private: bool,
    /// An external archiver with the placeholders `{url}` and `{out}`; empty = built in.
    pub command: Vec<String>,
    /// The `User-Agent` of the requests.
    pub user_agent: String,
}

impl Default for ArchiveOptions {
    /// The bounds of D22, public addresses only, the built-in archiver.
    fn default() -> ArchiveOptions {
        ArchiveOptions {
            max_bytes: limits::ARCHIVE_MAX_BYTES,
            timeout: limits::ARCHIVE_TIMEOUT,
            allow_private: false,
            command: Vec::new(),
            user_agent: concat!("noted/", env!("CARGO_PKG_VERSION")).to_string(),
        }
    }
}

impl ArchiveOptions {
    /// The options that the `[archive]` table of `noted.toml` asks for; `allow_private` comes
    /// from the caller (the server's `archive.allow_private`, false elsewhere).
    pub fn from_config(config: &ArchiveConfig, allow_private: bool) -> ArchiveOptions {
        todo!()
    }
}

/// The result of an archive: the blob is in the store and its description doc is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archived {
    /// The blob.
    pub blob: Hash,
    /// Its media type, for example `text/html`.
    pub media_type: String,
    /// The title of the page, when it has one.
    pub title: Option<String>,
    /// What was left out, one sentence each (an asset that failed or was too large, …).
    pub warnings: Vec<String>,
}

/// Why a resource was not archived. Nothing was stored.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    /// Not an absolute `http` or `https` URL.
    #[error("{0:?} is not an http or https URL")]
    BadUrl(String),
    /// The host resolves to an address that the address rules refuse (§8 step 1).
    #[error("{url} is at {addr}, which is not a public address")]
    Forbidden {
        /// The URL of the request, redirect or asset.
        url: String,
        /// The address.
        addr: std::net::IpAddr,
    },
    /// The host name does not resolve.
    #[error("cannot resolve {host}: {reason}")]
    Resolve {
        /// The host name.
        host: String,
        /// The resolver's message.
        reason: String,
    },
    /// More than [`limits::MAX_REDIRECTS`] redirects.
    #[error("too many redirects")]
    TooManyRedirects,
    /// The download is larger than the limit.
    #[error("too large: the limit is {limit} bytes")]
    TooLarge {
        /// The limit in bytes.
        limit: u64,
    },
    /// The time limit passed.
    #[error("timed out after {} s", .0.as_secs())]
    Timeout(Duration),
    /// The server answered with an error status.
    #[error("{url} answered {status}")]
    Http {
        /// The URL.
        url: String,
        /// The HTTP status.
        status: u16,
    },
    /// The request failed: connection, TLS or a broken answer.
    #[error("cannot fetch {url}: {reason}")]
    Fetch {
        /// The URL.
        url: String,
        /// The cause.
        reason: String,
    },
    /// The external archiver could not be started, failed or wrote no output.
    #[error("the archive command failed: {0}")]
    Command(String),
    /// The store refused the blob or its description.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A local file system error.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Archives `url` into the store over HTTP: steps 1 to 5 of §8. The caller then records the
/// blob with `noted_core::ops::set_archive`.
pub fn archive_url(
    store: &Store,
    url: &str,
    opts: &ArchiveOptions,
) -> Result<Archived, ArchiveError> {
    todo!()
}

/// As [`archive_url`], with the HTTP layer given by the caller; tests pass canned responses.
pub fn archive_url_with(
    store: &Store,
    url: &str,
    opts: &ArchiveOptions,
    fetcher: &dyn Fetch,
) -> Result<Archived, ArchiveError> {
    todo!()
}
