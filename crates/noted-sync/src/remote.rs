//! The server as the sync engine sees it: the `Remote` trait and its HTTP implementation
//! (§5.5, §7.1).

// Stub of WP-00: WP-42 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use std::io;

use noted_core::proto;
use noted_core::{DocPath, Expect, Hash, Store};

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
#[derive(Debug, Clone)]
pub struct HttpRemote {
    url: String,
    token: Option<String>,
    agent: ureq::Agent,
}

impl HttpRemote {
    /// A client for the server at `url` (the base URL, without `/api/v1`). `token` is the
    /// bearer token; `None` for a server that runs without auth on loopback. Connects to
    /// nothing yet.
    pub fn new(url: &str, token: Option<&str>) -> Result<HttpRemote, RemoteError> {
        todo!()
    }
}

impl Remote for HttpRemote {
    fn url(&self) -> &str {
        &self.url
    }

    fn info(&self) -> Result<proto::Info, RemoteError> {
        todo!()
    }

    fn changes(&self, since: u64, limit: usize) -> Result<proto::ChangePage, RemoteError> {
        todo!()
    }

    fn get_doc(&self, path: &DocPath) -> Result<Option<(Vec<u8>, Hash)>, RemoteError> {
        todo!()
    }

    fn put_doc(
        &self,
        path: &DocPath,
        bytes: &[u8],
        expect: Expect,
    ) -> Result<proto::Written, RemoteError> {
        todo!()
    }

    fn delete_doc(&self, path: &DocPath, expect: Expect) -> Result<proto::Written, RemoteError> {
        todo!()
    }

    fn has_blob(&self, h: &Hash) -> Result<bool, RemoteError> {
        todo!()
    }

    fn get_blob(&self, h: &Hash, out: &mut dyn io::Write) -> Result<bool, RemoteError> {
        todo!()
    }

    fn put_blob(&self, h: &Hash, body: &mut dyn io::Read, size: u64) -> Result<(), RemoteError> {
        todo!()
    }
}

/// The remote of a store: the URL from `.noted/local.toml` and the token from
/// `.noted/credentials.toml`. `SyncError::NoRemote` when the store has none.
pub fn open_remote(store: &Store) -> Result<HttpRemote, SyncError> {
    todo!()
}
