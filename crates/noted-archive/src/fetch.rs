//! The HTTP layer of the archiver. It is a trait so that tests use canned responses.

use noted_core::limits;
use std::io::Read;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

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

/// A failed request and its charge against the archive's decoded-body budget.
#[derive(Debug)]
pub struct FetchFailure {
    /// The request error.
    pub error: ArchiveError,
    /// Zero before body consumption; charge the request allowance when consumption is unknown.
    pub body_bytes: u64,
}

/// What the archiver needs from the network.
pub trait Fetch: Send + Sync {
    /// The addresses of a host name. An IP literal resolves to itself.
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ArchiveError>;
    /// Resolves within the archive's remaining time. Blocking resolvers must override this.
    fn resolve_with_timeout(
        &self,
        host: &str,
        _timeout: Duration,
    ) -> Result<Vec<IpAddr>, ArchiveError> {
        self.resolve(host)
    }
    /// Sends one `GET` and reads the body within the bounds of the request.
    fn get(&self, request: &FetchRequest) -> Result<FetchResponse, ArchiveError>;

    /// As `get`, with byte accounting on failure. Unmetered failures conservatively use the allowance.
    fn get_counted(&self, request: &FetchRequest) -> Result<FetchResponse, FetchFailure> {
        self.get(request).map_err(|error| FetchFailure {
            error,
            body_bytes: request.max_bytes,
        })
    }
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
        self.resolve_with_timeout(host, limits::ARCHIVE_TIMEOUT)
    }

    fn resolve_with_timeout(
        &self,
        host: &str,
        timeout: Duration,
    ) -> Result<Vec<IpAddr>, ArchiveError> {
        static ACTIVE: AtomicUsize = AtomicUsize::new(0);
        let host = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = host.parse() {
            return Ok(vec![ip]);
        }
        let host = host.to_owned();
        let rx = spawn_resolver(&ACTIVE, move || {
            (host.as_str(), 0)
                .to_socket_addrs()
                .map(|addrs| addrs.map(|a| a.ip()).collect())
                .map_err(|err| ArchiveError::Resolve {
                    host,
                    reason: err.to_string(),
                })
        })?;
        rx.recv_timeout(timeout)
            .map_err(|_| ArchiveError::Timeout(timeout))?
    }

    fn get(&self, request: &FetchRequest) -> Result<FetchResponse, ArchiveError> {
        self.get_counted(request).map_err(|failure| failure.error)
    }

    fn get_counted(&self, request: &FetchRequest) -> Result<FetchResponse, FetchFailure> {
        crate::guard::validate_url(&request.url).map_err(|error| FetchFailure {
            error,
            body_bytes: 0,
        })?;
        let port = request
            .url
            .port_or_known_default()
            .ok_or_else(|| FetchFailure {
                error: ArchiveError::BadUrl("missing port".into()),
                body_bytes: 0,
            })?;
        let resolver = Pinned(
            request
                .addrs
                .iter()
                .map(|ip| SocketAddr::new(*ip, port))
                .collect(),
        );
        #[allow(deprecated)]
        // D19 specifies the ring provider; never install a process-wide default.
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .build();
        let config = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .tls_config(tls)
            .timeout_global(Some(request.timeout))
            .build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), resolver);
        let map_error = |err: ureq::Error| match err {
            ureq::Error::Timeout(_) => ArchiveError::Timeout(request.timeout),
            ureq::Error::BodyExceedsLimit(limit) => ArchiveError::TooLarge { limit },
            _ => ArchiveError::Fetch {
                url: crate::guard::display_url(&request.url),
                // Transport error details may echo the request target or origin headers.
                reason: "HTTP transfer failed".into(),
            },
        };
        let mut response = agent
            .get(request.url.as_str())
            .header("User-Agent", &request.user_agent)
            .call()
            .map_err(|err| FetchFailure {
                error: map_error(err),
                body_bytes: 0,
            })?;
        let header = |name| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let status = response.status().as_u16();
        Ok(FetchResponse {
            status,
            location: header("location"),
            content_type: header("content-type"),
            body: if response.status().is_success() {
                let mut body = Vec::new();
                response
                    .body_mut()
                    .with_config()
                    .limit(request.max_bytes)
                    .reader()
                    .read_to_end(&mut body)
                    .map_err(|err| {
                        let err = ureq::Error::from(err);
                        let body_bytes = match err {
                            ureq::Error::BodyExceedsLimit(n) => n.saturating_add(1),
                            ureq::Error::Decompress(..) => request.max_bytes,
                            _ => body.len() as u64,
                        };
                        FetchFailure {
                            error: map_error(err),
                            body_bytes,
                        }
                    })?;
                body
            } else {
                Vec::new()
            },
        })
    }
}

#[derive(Debug)]
struct Pinned(Vec<SocketAddr>);

// Keep the charge in the resolver thread even if the caller stops waiting.
fn spawn_resolver<T: Send + 'static>(
    active: &'static AtomicUsize,
    lookup: impl FnOnce() -> T + Send + 'static,
) -> Result<mpsc::Receiver<T>, ArchiveError> {
    struct Slot(&'static AtomicUsize);
    impl Drop for Slot {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let previous = active.fetch_add(1, Ordering::Relaxed);
    let slot = Slot(active);
    if previous >= limits::ARCHIVE_MAX_RESOLVERS {
        return Err(ArchiveError::ResolverBusy);
    }
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new().spawn(move || {
        let result = lookup();
        drop(slot);
        let _ = tx.send(result);
    })?;
    Ok(rx)
}

impl Resolver for Pinned {
    fn resolve(
        &self,
        _: &ureq::http::Uri,
        _: &ureq::config::Config,
        _: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut addrs = self.empty();
        for addr in &self.0 {
            if addrs.try_push(*addr).is_err() {
                break;
            }
        }
        if addrs.is_empty() {
            Err(ureq::Error::HostNotFound)
        } else {
            Ok(addrs)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolver_timeout_does_not_release_the_running_lookup() {
        static ACTIVE: AtomicUsize = AtomicUsize::new(limits::ARCHIVE_MAX_RESOLVERS - 1);
        let (release, wait) = mpsc::channel();
        let result = spawn_resolver(&ACTIVE, move || wait.recv().unwrap()).unwrap();
        assert_eq!(
            result.recv_timeout(Duration::ZERO),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        assert!(matches!(
            spawn_resolver(&ACTIVE, || ()),
            Err(ArchiveError::ResolverBusy)
        ));
        release.send(()).unwrap();
        result.recv().unwrap();
        spawn_resolver(&ACTIVE, || ()).unwrap().recv().unwrap();
    }
}
