//! The JSON bodies of the sync API (§7.1). The docs themselves travel as raw bytes.

use serde::{Deserialize, Serialize};

use crate::hash::Hash;
use crate::id::ItemId;
use crate::path::DocPath;

pub use crate::store::{Change, ChangePage};

/// The protocol version this code speaks.
pub const PROTOCOL: u32 = 1;
/// Request header advertising the highest supported schema.
pub const SCHEMA_HEADER: &str = "Noted-Schema";
fn one() -> u32 {
    // v1.1 adapter: WP-106b replaces this body.
    1
}
/// The path prefix of the API.
pub const API_PREFIX: &str = "/api/v1";

/// The answer of `GET /api/v1/info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
    /// The protocol version of the server.
    pub protocol: u32,
    /// The id of the store it serves.
    pub store_id: ItemId,
    /// The name of the store.
    pub name: String,
    /// The schema of the store.
    pub schema: u32,
    /// Highest schema supported by the server.
    #[serde(default = "one")]
    pub max_schema: u32,
    /// The sequence number of its newest change.
    pub seq: u64,
    /// The version of the server binary.
    pub version: String,
}

/// The query of `GET /api/v1/changes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChangesQuery {
    /// Return changes with a larger sequence number. Default: 0.
    #[serde(default)]
    pub since: u64,
    /// The most changes to return. Default and upper bound:
    /// [`crate::limits::MAX_CHANGE_PAGE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// The answer to an accepted `PUT` or `DELETE` of a doc.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Written {
    /// The sequence number of the change.
    pub seq: u64,
    /// The hash of the stored bytes; absent after a `DELETE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<Hash>,
}

/// The body of every error answer: `{"error":{"code":"…","message":"…"}}`. A 412 also has
/// the key `current`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// The error.
    pub error: ErrorDetail,
    /// Only in a 412: the hash of the doc on the server, `null` when it does not exist.
    #[serde(
        default,
        deserialize_with = "present_hash",
        skip_serializing_if = "Option::is_none"
    )]
    pub current: Option<Option<Hash>>,
}

fn present_hash<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<Hash>>, D::Error> {
    Option::<Hash>::deserialize(d).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_without_max_schema_means_schema_one() {
        let old = serde_json::json!({ "protocol": 1, "store_id": ItemId::from_parts(0, 1),
            "name": "fixture", "schema": 1, "seq": 0, "version": "old" });
        let info: Info = serde_json::from_value(old).unwrap();
        assert_eq!(info.max_schema, 1);
    }

    #[test]
    fn current_round_trips_missing_null_and_hash() {
        for current in [None, Some(None), Some(Some(Hash::of(b"doc")))] {
            let body = ErrorBody {
                current,
                error: ErrorDetail {
                    code: "test".into(),
                    message: "test".into(),
                },
            };
            let wire = serde_json::to_value(&body).unwrap();
            assert_eq!(
                wire.get("current").cloned(),
                current.map(|hash| serde_json::json!(hash))
            );
            assert_eq!(serde_json::from_value::<ErrorBody>(wire).unwrap(), body);
        }
    }
}

/// The inner object of [`ErrorBody`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetail {
    /// A stable word for programs; one of the constants in [`code`].
    pub code: String,
    /// A sentence for people.
    pub message: String,
}

/// The values of [`ErrorDetail::code`].
pub mod code {
    /// 401: missing or unknown token.
    pub const UNAUTHORIZED: &str = "unauthorized";
    /// 404: no such doc, blob or route.
    pub const NOT_FOUND: &str = "not_found";
    /// 412: the precondition does not hold.
    pub const STALE: &str = "stale";
    /// 413: the body is larger than the limit.
    pub const TOO_LARGE: &str = "too_large";
    /// 503: all blob upload slots are in use.
    pub const UPLOAD_BUSY: &str = "upload_busy";
    /// 408: the absolute blob body deadline expired.
    pub const UPLOAD_TIMEOUT: &str = "upload_timeout";
    /// 422: the bytes are not valid for the doc, or a blob does not have the named hash.
    pub const INVALID: &str = "invalid";
    /// 428: a `PUT` or `DELETE` of a doc without `If-Match` or `If-None-Match`.
    pub const PRECONDITION_REQUIRED: &str = "precondition_required";
    /// 400: a malformed request.
    pub const BAD_REQUEST: &str = "bad_request";
    /// 500: the server failed.
    pub const INTERNAL: &str = "internal";
}

/// The data of the SSE event `hello`, sent first on `GET /api/v1/events` and `GET /events`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// The sequence number of the newest change.
    pub seq: u64,
}

/// The data of the SSE event `changed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    /// The sequence number of the newest change.
    pub seq: u64,
    /// The docs that changed; sent on `GET /events` only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<DocPath>,
}
