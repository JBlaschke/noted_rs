//! The HTTP layer of the archiver. It is a trait so that tests use canned responses.

use std::net::IpAddr;
use std::time::Duration;

use url::Url;

use crate::ArchiveError;

/// One `GET` request. Redirects are not followed by the fetcher: the archiver checks every
/// hop against the address rules itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchRequest {
    /// The URL, `http` or `https`.
    pub url: Url,
    /// The addresses to connect to: the result of [`Fetch::resolve`] for the URL's host,
    /// already checked against the address rules. The fetcher must not resolve again.
    pub addrs: Vec<IpAddr>,
    /// Stop with `ArchiveError::TooLarge` when the body is larger.
    pub max_bytes: u64,
    /// Stop with `ArchiveError::Timeout` when the whole request takes longer.
    pub timeout: Duration,
    /// The `User-Agent` header.
    pub user_agent: String,
}

/// The answer to a [`FetchRequest`], whatever its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchResponse {
    /// The HTTP status.
    pub status: u16,
    /// The `Location` header of a redirect.
    pub location: Option<String>,
    /// The `Content-Type` header as sent, with its parameters.
    pub content_type: Option<String>,
    /// The body, decoded from its transfer and content encoding.
    pub body: Vec<u8>,
}

/// What the archiver needs from the network.
pub trait Fetch: Send + Sync {
    /// The addresses of a host name. An IP literal resolves to itself.
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ArchiveError>;
    /// Sends one `GET` and reads the body within the bounds of the request.
    fn get(&self, request: &FetchRequest) -> Result<FetchResponse, ArchiveError>;
}

/// The real network: the system resolver and `ureq` (rustls with the `ring` provider).
#[derive(Debug, Clone, Default)]
pub struct HttpFetcher {
    _private: (),
}

impl HttpFetcher {
    /// A fetcher with default settings.
    pub fn new() -> HttpFetcher {
        HttpFetcher::default()
    }
}

impl Fetch for HttpFetcher {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ArchiveError> {
        todo!()
    }

    fn get(&self, request: &FetchRequest) -> Result<FetchResponse, ArchiveError> {
        todo!()
    }
}
