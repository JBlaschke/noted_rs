//! The server as the sync engine sees it: the `Remote` trait and its HTTP implementation
//! (§5.5, §7.1).

use std::fmt;
use std::io::{self, BufReader, Read};
use std::sync::Arc;

use noted_core::{DocPath, Expect, Hash, Store};
use noted_core::{limits, proto};
use serde::de::DeserializeOwned;
use ureq::http::{HeaderValue, Request, Response};

use crate::engine::SyncError;

/// The calls of the sync API. Implemented by [`HttpRemote`] and, in tests, by in-process
/// doubles.
pub trait Remote {
    /// The base URL of the server, as stored in `.noted/local.toml` and `sync/state.json`.
    fn url(&self) -> &str;
    /// `GET /api/v1/info`.
    fn info(&self) -> Result<proto::Info, RemoteError>;
    /// `GET /api/v1/changes?since=&limit=`.
    fn changes(&self, since: u64, limit: usize) -> Result<proto::ChangePage, RemoteError>;
    /// `GET /api/v1/docs/{path}`; `None` when the doc is absent or deleted.
    fn get_doc(&self, path: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, RemoteError>;
    /// `PUT /api/v1/docs/{path}`. `Expect::Hash` is sent as `If-Match`, `Expect::Absent` as
    /// `If-None-Match: *`; `Expect::Any` is not allowed and gives `RemoteError::Protocol`.
    /// A 412 is `RemoteError::Stale`.
    fn put_doc(
        &self,
        path: &DocPath,
        bytes: &[u8],
        expect: Expect,
    ) -> Result<proto::Written, RemoteError>;
    /// `DELETE /api/v1/docs/{path}` with `If-Match`.
    fn delete_doc(&self, path: &DocPath, expect: Expect) -> Result<proto::Written, RemoteError>;
    /// `HEAD /api/v1/blobs/{sha256}`.
    fn has_blob(&self, h: &Hash) -> Result<bool, RemoteError>;
    /// `GET /api/v1/blobs/{sha256}`, written to `out`; `false` when the server has no such
    /// blob. The caller checks the hash.
    fn get_blob(&self, h: &Hash, out: &mut dyn io::Write) -> Result<bool, RemoteError>;
    /// `PUT /api/v1/blobs/{sha256}` with `size` bytes read from `body`.
    fn put_blob(&self, h: &Hash, body: &mut dyn io::Read, size: u64) -> Result<(), RemoteError>;
}

/// Why a call to the server failed.
#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    /// 412: the doc on the server is not what the caller expected to replace.
    #[error("{path} was changed on the server in the meantime")]
    Stale {
        /// The doc.
        path: DocPath,
        /// Its hash on the server; `None` when it does not exist there.
        current: Option<Hash>,
    },
    /// 401: missing or unknown token.
    #[error("the server refused the token; run `noted login`")]
    Unauthorized,
    /// Another answer that is an error (413, 422, 428, 5xx, …).
    #[error("the server answered {status}: {message}")]
    Rejected {
        /// The HTTP status.
        status: u16,
        /// The `code` of the error body; empty when the body was not understood.
        code: String,
        /// The `message` of the error body, or the status text.
        message: String,
    },
    /// The server was not reached: DNS, connection, TLS or timeout.
    #[error("cannot reach the server: {0}")]
    Transport(String),
    /// The server answered with something this client does not understand, or the call is
    /// not allowed by the protocol.
    #[error("unexpected answer from the server: {0}")]
    Protocol(String),
    /// Reading the body to send or writing the received body failed locally.
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// The sync API over HTTP with `ureq` (blocking; rustls with the `ring` provider).
#[derive(Clone)]
pub struct HttpRemote {
    url: String,
    authorization: Option<HeaderValue>,
    agent: ureq::Agent,
}

impl HttpRemote {
    /// A client for the server at `url` (the base URL, without `/api/v1`). `token` is the
    /// bearer token; `None` for a server that runs without auth on loopback. Connects to
    /// nothing yet.
    pub fn new(url: &str, token: Option<&str>) -> Result<HttpRemote, RemoteError> {
        let endpoint = parse_base_url(url)?;
        let url = endpoint.as_str().trim_end_matches('/').to_owned();
        let local_http = token.is_some() && endpoint.scheme() == "http";
        if local_http {
            let local = match endpoint.host() {
                Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                Some(url::Host::Domain("localhost")) => true,
                _ => false,
            };
            if !local {
                return Err(protocol(
                    "a bearer token requires HTTPS or a loopback HTTP server",
                ));
            }
        }
        let authorization = token
            .map(|token| {
                if contains_credential(&url, token) {
                    return Err(protocol("server URL contains the bearer token"));
                }
                let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
                    .map_err(|_| protocol("invalid bearer token"))?;
                value.set_sensitive(true);
                Ok(value)
            })
            .transpose()?;
        #[allow(deprecated)] // ureq exposes explicit per-agent providers through this API.
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0);
        let agent = if local_http {
            let config = config.proxy(None).build();
            if endpoint.domain() == Some("localhost") {
                ureq::Agent::with_parts(
                    config,
                    ureq::unversioned::transport::DefaultConnector::default(),
                    Localhost,
                )
            } else {
                config.into()
            }
        } else {
            config.build().into()
        };
        Ok(Self {
            url,
            authorization,
            agent,
        })
    }

    fn request(&self, method: &str, route: &str) -> ureq::http::request::Builder {
        let mut req = Request::builder()
            .method(method)
            .uri(format!("{}{}{route}", self.url, proto::API_PREFIX))
            .header(proto::SCHEMA_HEADER, noted_core::config::SCHEMA);
        if let Some(value) = &self.authorization {
            req = req.header("Authorization", value);
        }
        req
    }

    fn send(
        &self,
        req: ureq::http::request::Builder,
        body: impl ureq::AsSendBody,
    ) -> Result<Response<ureq::Body>, RemoteError> {
        let req = req.body(body).map_err(|_| protocol("invalid request"))?;
        self.agent
            .run(req)
            .map_err(|_| RemoteError::Transport("HTTP request failed".into()))
    }

    fn checked(
        &self,
        mut res: Response<ureq::Body>,
        path: Option<&DocPath>,
        accepted: &[u16],
    ) -> Result<Response<ureq::Body>, RemoteError> {
        let status = res.status();
        if accepted.contains(&status.as_u16()) {
            return Ok(res);
        }
        if status.as_u16() == 401 {
            return Err(RemoteError::Unauthorized);
        }
        let body = json::<proto::ErrorBody>(&mut res).ok();
        if status.as_u16() == 412 {
            let current = body
                .and_then(|e| e.current)
                .ok_or_else(|| protocol("missing or invalid current hash in stale response"))?;
            let path = path
                .ok_or_else(|| protocol("unexpected stale response"))?
                .clone();
            return Err(RemoteError::Stale { path, current });
        }
        let (mut code, mut message) = body
            .map(|b| (b.error.code, b.error.message))
            .unwrap_or_else(|| {
                (
                    String::new(),
                    status.canonical_reason().unwrap_or("request failed").into(),
                )
            });
        if let Some(secret) = self.authorization.as_ref().and_then(|v| {
            std::str::from_utf8(v.as_bytes())
                .ok()?
                .strip_prefix("Bearer ")
        }) {
            for field in [&mut code, &mut message] {
                if contains_credential(field, secret) {
                    *field = "[redacted]".into();
                }
            }
        }
        Err(RemoteError::Rejected {
            status: status.as_u16(),
            code,
            message,
        })
    }
}

// Compare bytes after one URL percent-decoding pass. '+' is literal in a path;
// invalid escapes and non-UTF-8 bytes elsewhere must not hide a matching substring.
fn contains_credential(text: &str, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    if text.contains(token) {
        return true;
    }
    if !text.contains('%') {
        return false;
    }
    let mut input = text.as_bytes();
    let mut decoded = Vec::with_capacity(input.len());
    while let Some((&first, rest)) = input.split_first() {
        if first == b'%'
            && let [hi, lo, tail @ ..] = rest
            && let (Some(hi), Some(lo)) =
                (char::from(*hi).to_digit(16), char::from(*lo).to_digit(16))
        {
            decoded.push((hi * 16 + lo) as u8);
            input = tail;
        } else {
            decoded.push(first);
            input = rest;
        }
    }
    decoded.windows(token.len()).any(|w| w == token.as_bytes())
}

impl fmt::Debug for HttpRemote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRemote")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

// An HTTP bearer for localhost must stay on the loopback interface regardless of DNS.
#[derive(Debug)]
struct Localhost;

impl ureq::unversioned::resolver::Resolver for Localhost {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        _: &ureq::config::Config,
        _: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut addresses = self.empty();
        let port = uri.port_u16().unwrap_or(80);
        addresses.push((std::net::Ipv4Addr::LOCALHOST, port).into());
        addresses.push((std::net::Ipv6Addr::LOCALHOST, port).into());
        Ok(addresses)
    }
}

pub(crate) fn base_url(input: &str) -> Result<String, RemoteError> {
    Ok(parse_base_url(input)?
        .as_str()
        .trim_end_matches('/')
        .to_owned())
}

fn parse_base_url(input: &str) -> Result<url::Url, RemoteError> {
    let u = url::Url::parse(input).map_err(|_| protocol("invalid server URL"))?;
    if !matches!(u.scheme(), "http" | "https")
        || u.host().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Err(protocol(
            "expected an HTTP server URL without credentials, query or fragment",
        ));
    }
    Ok(u)
}

pub(crate) fn protocol(msg: impl Into<String>) -> RemoteError {
    RemoteError::Protocol(msg.into())
}

fn bytes(res: &mut Response<ureq::Body>) -> Result<Vec<u8>, RemoteError> {
    let mut bytes = Vec::new();
    res.body_mut()
        .as_reader()
        .take(limits::MAX_DOC_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limits::MAX_DOC_BYTES {
        return Err(protocol("response exceeds document size limit"));
    }
    Ok(bytes)
}

fn json<T: DeserializeOwned>(res: &mut Response<ureq::Body>) -> Result<T, RemoteError> {
    serde_json::from_slice(&bytes(res)?).map_err(|_| protocol("invalid JSON response"))
}

// Stream the existing wire format: no second full JSON buffer and no unbounded Vec of changes.
#[derive(serde::Deserialize)]
#[serde(remote = "proto::ChangePage")]
struct WirePage {
    seq: u64,
    more: bool,
    #[serde(deserialize_with = "change_entries")]
    changes: Vec<proto::Change>,
}

fn change_entries<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<proto::Change>, D::Error> {
    struct Entries;
    impl<'de> serde::de::Visitor<'de> for Entries {
        type Value = Vec<proto::Change>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a bounded page of changes")
        }
        fn visit_seq<S: serde::de::SeqAccess<'de>>(
            self,
            mut seq: S,
        ) -> Result<Self::Value, S::Error> {
            let mut entries = Vec::new();
            while let Some(change) = seq.next_element()? {
                if entries.len() == limits::MAX_CHANGE_PAGE {
                    return Err(serde::de::Error::custom("too many changes in page"));
                }
                entries.push(change);
            }
            Ok(entries)
        }
    }
    d.deserialize_seq(Entries)
}

impl Remote for HttpRemote {
    fn url(&self) -> &str {
        &self.url
    }

    fn info(&self) -> Result<proto::Info, RemoteError> {
        let res = self.send(self.request("GET", "/info"), ())?;
        json(&mut self.checked(res, None, &[200])?)
    }

    fn changes(&self, since: u64, limit: usize) -> Result<proto::ChangePage, RemoteError> {
        let mut limit = limit.min(limits::MAX_CHANGE_PAGE);
        loop {
            let route = format!("/changes?since={since}&limit={limit}");
            let res = self.send(self.request("GET", &route), ())?;
            let mut res = self.checked(res, None, &[200])?;
            // This is a transport memory budget, not a document validation rule. A page
            // can contain many long actor names; shrink the request at the same cursor.
            let mut reader =
                BufReader::new(res.body_mut().as_reader().take(limits::MAX_BLOB_BYTES + 1));
            let mut decoder = serde_json::Deserializer::from_reader(&mut reader);
            let page = WirePage::deserialize(&mut decoder).and_then(|p| decoder.end().map(|()| p));
            if reader.into_inner().limit() == 0 {
                if limit <= 1 {
                    return Err(protocol("one change exceeds the response memory budget"));
                }
                limit = limit.div_ceil(2);
                continue;
            }
            let page = page.map_err(|error| {
                if error.is_io() {
                    RemoteError::Io(error.into())
                } else {
                    protocol("invalid change page")
                }
            })?;
            if page.changes.len() > limit {
                return Err(protocol("too many changes in page"));
            }
            return Ok(page);
        }
    }

    fn get_doc(&self, path: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, RemoteError> {
        let res = self.send(self.request("GET", &format!("/docs/{path}")), ())?;
        let mut res = self.checked(res, Some(path), &[200, 404])?;
        if res.status() == 404 {
            return Ok(None);
        }
        let hash = res
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix('"')?.strip_suffix('"')?.parse().ok())
            .ok_or_else(|| protocol(format!("{path}: invalid ETag")))?;
        let bytes = bytes(&mut res)?;
        if Hash::of(&bytes) != hash {
            return Err(protocol(format!("{path}: body does not match ETag")));
        }
        Ok(Some((bytes, hash)))
    }

    fn put_doc(
        &self,
        path: &DocPath,
        bytes: &[u8],
        expect: Expect,
    ) -> Result<proto::Written, RemoteError> {
        if bytes.len() as u64 > limits::MAX_DOC_BYTES {
            return Err(protocol(format!("{path}: exceeds document size limit")));
        }
        let req = self.request("PUT", &format!("/docs/{path}"));
        let req = match expect {
            Expect::Hash(h) => req.header("If-Match", format!("\"{h}\"")),
            Expect::Absent => req.header("If-None-Match", "*"),
            Expect::Any => return Err(protocol("PUT requires a precondition")),
        };
        let res = self.send(req, bytes)?;
        let written: proto::Written = json(&mut self.checked(res, Some(path), &[200])?)?;
        if written.hash != Some(Hash::of(bytes)) {
            return Err(protocol("wrong hash in PUT response"));
        }
        Ok(written)
    }

    fn delete_doc(&self, path: &DocPath, expect: Expect) -> Result<proto::Written, RemoteError> {
        let Expect::Hash(h) = expect else {
            return Err(protocol("DELETE requires a hash"));
        };
        let req = self
            .request("DELETE", &format!("/docs/{path}"))
            .header("If-Match", format!("\"{h}\""));
        let res = self.send(req, ())?;
        let written: proto::Written = json(&mut self.checked(res, Some(path), &[200])?)?;
        if written.hash.is_some() {
            return Err(protocol("unexpected hash in DELETE response"));
        }
        Ok(written)
    }

    fn has_blob(&self, h: &Hash) -> Result<bool, RemoteError> {
        let route = format!("/blobs/{h}");
        let mut res = self.send(self.request("HEAD", &route), ())?;
        if matches!(res.status().as_u16(), 413 | 422) {
            // HEAD has no diagnostic body. GET verifies the file before sending headers;
            // if already repaired we need only its status, never the successful body.
            res = self.send(self.request("GET", &route), ())?;
            return match self.checked(res, None, &[200, 404]) {
                Err(RemoteError::Rejected {
                    status: 413, code, ..
                }) if code == proto::code::TOO_LARGE => Ok(false),
                Err(RemoteError::Rejected {
                    status: 422, code, ..
                }) if code == proto::code::INVALID => Ok(false),
                other => other.map(|r| r.status() == 200),
            };
        }
        Ok(self.checked(res, None, &[200, 404])?.status() == 200)
    }

    fn get_blob(&self, h: &Hash, out: &mut dyn io::Write) -> Result<bool, RemoteError> {
        let res = self.send(self.request("GET", &format!("/blobs/{h}")), ())?;
        let mut res = self.checked(res, None, &[200, 404])?;
        if res.status() == 404 {
            return Ok(false);
        }
        let mut reader = res.body_mut().as_reader().take(limits::MAX_BLOB_BYTES + 1);
        let mut size = 0;
        let mut buf = [0; 16384];
        let mut hasher = noted_core::Hasher::new();
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if size > limits::MAX_BLOB_BYTES {
                return Err(protocol("blob exceeds size limit"));
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])?;
        }
        if hasher.finish() != *h {
            return Err(protocol("blob body does not match hash"));
        }
        Ok(true)
    }

    fn put_blob(&self, h: &Hash, body: &mut dyn io::Read, size: u64) -> Result<(), RemoteError> {
        if size > limits::MAX_BLOB_BYTES {
            return Err(protocol("blob exceeds size limit"));
        }
        let req = self
            .request("PUT", &format!("/blobs/{h}"))
            .header("Content-Length", size);
        let mut limited = body.take(size);
        let res = self.send(req, ureq::SendBody::from_reader(&mut limited))?;
        self.checked(res, None, &[200, 201])?;
        if limited.limit() != 0 {
            return Err(protocol("incomplete blob upload"));
        }
        Ok(())
    }
}

/// The remote of a store: the URL from `.noted/local.toml` and the token from
/// `.noted/credentials.toml`. `SyncError::NoRemote` when the store has none.
pub fn open_remote(store: &Store) -> Result<HttpRemote, SyncError> {
    let url = crate::state::configured_url(store)?.ok_or(SyncError::NoRemote)?;
    Ok(HttpRemote::new(
        &url,
        crate::state::token_for(store, &url)?.as_deref(),
    )?)
}

/// Makes verified blob bytes available locally, returning `false` if the remote lacks them.
///
/// A verified local copy needs no network call. Otherwise the download streams into a
/// temporary blob and is published only after the full transfer matches `hash`. Neither
/// metadata documents nor sync bases or cursors are changed.
pub fn fetch_blob(store: &Store, remote: &dyn Remote, hash: &Hash) -> Result<bool, SyncError> {
    if store.has_blob(hash) {
        return Ok(true);
    }
    fetch_missing_blob(store, remote, hash)
}

/// Streams and verifies a download after the caller has checked local availability.
pub(crate) fn fetch_missing_blob(
    store: &Store,
    remote: &dyn Remote,
    hash: &Hash,
) -> Result<bool, SyncError> {
    let mut writer = store.blob_writer()?;
    if !remote.get_blob(hash, &mut writer)? {
        return Ok(false);
    }
    writer.finish(Some(hash))?;
    Ok(true)
}
