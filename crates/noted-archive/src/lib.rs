//! The archiver of `noted`: fetch a web resource, make it one self-contained file and store
//! it as a blob (D16, `docs/DESIGN.md` §5.6 and §8).
//!
//! Everything here is blocking (D19).

#![forbid(unsafe_code)]

pub mod fetch;
pub mod guard;
pub mod inline;

mod command;
mod text;

use std::net::IpAddr;
use std::time::{Duration, Instant};
use url::{Host, Url};

use noted_core::config::ArchiveConfig;
use noted_core::{BlobMeta, DocPath, Expect, Hash, Store, StoreError, limits};

pub use fetch::{Fetch, FetchFailure, FetchRequest, FetchResponse, HttpFetcher};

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
        let approved = std::env::var("NOTED_ARCHIVE_COMMAND")
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .filter(|argv| !argv.is_empty() && argv == &config.command);
        Self {
            command: approved.unwrap_or_default(),
            max_bytes: config.max_bytes,
            allow_private,
            ..Self::default()
        }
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

/// Why no archive was returned. A failed description write can leave unreferenced blob bytes.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    /// Not an absolute `http` or `https` URL.
    #[error("invalid archive URL: {0}")]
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
    /// All system resolver workers are still occupied.
    #[error("archive resolver is busy")]
    ResolverBusy,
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
    archive_url_with(store, url, opts, &HttpFetcher::new())
}

/// As [`archive_url`], with the HTTP layer given by the caller; tests pass canned responses.
pub fn archive_url_with(
    store: &Store,
    url: &str,
    opts: &ArchiveOptions,
    fetcher: &dyn Fetch,
) -> Result<Archived, ArchiveError> {
    // Both the CLI and dashboard use this boundary. Protocol and parser traces can
    // echo the request target or original markup, even when retrieval succeeds.
    let _quiet = tracing::dispatcher::set_default(&tracing::Dispatch::none());
    let mut download = Download {
        start: Instant::now(),
        remaining: opts.max_bytes,
        opts,
        fetcher,
    };
    let mut url = Url::parse(url).map_err(|err| ArchiveError::BadUrl(err.to_string()))?;
    url.set_fragment(None);
    let (url, mut asset, title, warnings) = if opts.command.is_empty() {
        let inline::Fetched {
            url,
            mut asset,
            encoding,
        } = download.get(url, limits::MAX_BLOB_BYTES)?;
        let mut title = None;
        let mut warnings = Vec::new();
        if asset.media_type == "text/html" {
            let (html, encoding) = text::html(&asset.body, encoding);
            let inlined = download.inline(&html, &url, encoding)?;
            asset.body = inlined.html.into_bytes();
            title = inlined.title;
            warnings = inlined.warnings;
        }
        (url, asset, title, warnings)
    } else {
        download.addresses(&url)?;
        let body = command::run(
            &opts.command,
            &url,
            opts.max_bytes.min(limits::MAX_BLOB_BYTES),
            || download.time_left(),
        )?;
        let doc = dom_query::Document::from(text::html(&body, None).0.as_ref());
        (
            url,
            inline::Asset {
                media_type: "text/html".into(),
                body,
            },
            inline::title(&doc),
            Vec::new(),
        )
    };
    download.time_left()?;
    let size = asset.body.len() as u64;
    if size > limits::MAX_BLOB_BYTES {
        return Err(ArchiveError::TooLarge {
            limit: limits::MAX_BLOB_BYTES,
        });
    }
    let blob = store.put_blob(&asset.body)?;
    let path = DocPath::blob_meta(&blob);
    let meta = BlobMeta {
        schema: noted_core::config::SCHEMA,
        sha256: blob,
        size,
        media_type: asset.media_type.clone(),
        file_name: Some(file_name(&url, &asset.media_type)),
    };
    match store.write(&path, &meta.to_bytes(), Expect::Absent, "archive") {
        Ok(_) => (),
        Err(err @ StoreError::Stale { .. }) => {
            // A previous archive (possibly concurrent) owns the immutable description.
            let existing = store
                .blob_meta(&blob)?
                .filter(|meta| meta.size == size)
                .ok_or(err)?;
            asset.media_type = existing.media_type;
        }
        Err(err) => return Err(err.into()),
    }
    Ok(Archived {
        blob,
        media_type: asset.media_type,
        title,
        warnings,
    })
}

fn file_name(url: &Url, media_type: &str) -> String {
    let name = url
        .path_segments()
        .and_then(|mut parts| parts.next_back())
        .filter(|s| !s.is_empty());
    let name = name.or_else(|| url.host_str()).unwrap_or("archive");
    if media_type == "text/html"
        && !name.to_ascii_lowercase().ends_with(".html")
        && !name.to_ascii_lowercase().ends_with(".htm")
    {
        format!("{name}.html")
    } else {
        name.into()
    }
}

struct Download<'a> {
    start: Instant,
    remaining: u64,
    opts: &'a ArchiveOptions,
    fetcher: &'a dyn Fetch,
}

impl Download<'_> {
    fn inline(
        &mut self,
        html: &str,
        url: &Url,
        encoding: &'static encoding_rs::Encoding,
    ) -> Result<inline::Inlined, ArchiveError> {
        let mut fatal = None;
        let mut fetch = |asset: &Url| {
            if fatal.is_some() {
                return Err("archive budget exhausted".into());
            }
            self.get(asset.clone(), limits::ARCHIVE_MAX_ASSET_BYTES).map_err(|err| {
                let message = err.to_string();
                // A single asset can be skipped. Exhausting the shared budget ends the archive.
                let exhausted = matches!(err, ArchiveError::TooLarge {limit} if limit < limits::ARCHIVE_MAX_ASSET_BYTES);
                if exhausted || matches!(err, ArchiveError::Timeout(_)) { fatal = Some(err); }
                message
            })
        };
        let result =
            inline::inline_resolved(html, url, jiff::Timestamp::now(), encoding, &mut fetch);
        fatal.map_or(Ok(result), Err)
    }

    fn time_left(&self) -> Result<Duration, ArchiveError> {
        self.opts
            .timeout
            .checked_sub(self.start.elapsed())
            .filter(|d| !d.is_zero())
            .ok_or(ArchiveError::Timeout(self.opts.timeout))
    }

    fn addresses(&self, url: &Url) -> Result<Vec<IpAddr>, ArchiveError> {
        let timeout = self.time_left()?;
        guard::validate_url(url)?;
        let addrs = match url.host() {
            Some(Host::Domain(host)) => self.fetcher.resolve_with_timeout(host, timeout)?,
            Some(Host::Ipv4(ip)) => vec![ip.into()],
            Some(Host::Ipv6(ip)) => vec![ip.into()],
            None => return Err(ArchiveError::BadUrl("missing host".into())),
        };
        guard::check(url, &addrs, self.opts.allow_private)?;
        Ok(addrs)
    }

    fn get(&mut self, mut url: Url, limit: u64) -> Result<inline::Fetched, ArchiveError> {
        for hop in 0..=limits::MAX_REDIRECTS {
            let addrs = self.addresses(&url)?;
            let max_bytes = self.remaining.min(limit);
            let request = FetchRequest {
                url: url.clone(),
                addrs,
                max_bytes,
                timeout: self.time_left()?,
                user_agent: self.opts.user_agent.clone(),
            };
            let result = self.fetcher.get_counted(&request);
            self.time_left()?;
            let charge = match &result {
                Ok(r) => r.body.len() as u64,
                Err(failure) => failure.body_bytes,
            };
            self.remaining = self.remaining.saturating_sub(charge);
            let response = result.map_err(|failure| failure.error)?;
            if charge > max_bytes {
                return Err(ArchiveError::TooLarge { limit: max_bytes });
            }
            match response.status {
                200..=299 => {
                    let media_type = media_type(response.content_type.as_deref());
                    return Ok(inline::Fetched {
                        url,
                        encoding: response.content_type.as_deref().and_then(text::charset),
                        asset: inline::Asset {
                            media_type,
                            body: response.body,
                        },
                    });
                }
                301 | 302 | 303 | 307 | 308 => {
                    if hop == limits::MAX_REDIRECTS {
                        return Err(ArchiveError::TooManyRedirects);
                    }
                    let location = response.location.ok_or_else(|| ArchiveError::Fetch {
                        url: guard::display_url(&url),
                        reason: "redirect without location".into(),
                    })?;
                    url = url
                        .join(&location)
                        .map_err(|err| ArchiveError::BadUrl(err.to_string()))?;
                    url.set_fragment(None);
                }
                status => {
                    return Err(ArchiveError::Http {
                        url: guard::display_url(&url),
                        status,
                    });
                }
            }
        }
        Err(ArchiveError::TooManyRedirects)
    }
}

fn media_type(header: Option<&str>) -> String {
    let ty = header
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim();
    let token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c))
    };
    if ty
        .split_once('/')
        .is_some_and(|(a, b)| token(a) && token(b))
    {
        ty.to_ascii_lowercase()
    } else {
        "application/octet-stream".into()
    }
}
