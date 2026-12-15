//! The merge of event logs: the union of lines by event id, sorted by (`at`, `id`).

use crate::events::EventId;
use crate::merge::Merged;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

// A future event type still has a sortable header. Keep the actual line rather
// than decoding and re-encoding an Event, which would lose extension fields.
#[derive(Deserialize)]
struct Header {
    id: EventId,
    at: jiff::Timestamp,
}

/// Merges three versions of an event log; never a conflict.
pub(crate) fn merge(base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Merged {
    let mut by_id = BTreeMap::new();
    let mut opaque = BTreeSet::new();
    for bytes in base.into_iter().chain([local, remote]) {
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        for line in bytes.split(|&b| b == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() {
                continue;
            }
            if let Some(header) = std::str::from_utf8(line)
                .ok()
                .and_then(|s| serde_json::from_str::<Header>(s).ok())
            {
                by_id.insert(header.id, (header.at, line));
            } else {
                opaque.insert(line);
            }
        }
    }
    let mut events: Vec<_> = by_id.into_iter().collect();
    events.sort_unstable_by_key(|(id, (at, _))| (*at, *id));
    let mut bytes = Vec::new();
    for line in events.into_iter().map(|(_, (_, line))| line).chain(opaque) {
        bytes.extend_from_slice(line);
        bytes.push(b'\n');
    }
    Merged {
        bytes,
        conflicts: Vec::new(),
    }
}
