//! The merge of event logs: the union of lines by event id, sorted by (`at`, `id`).

use crate::events::{self, EventId};
use crate::merge::Merged;
use std::collections::{BTreeMap, BTreeSet};

const BOM: &[u8] = b"\xef\xbb\xbf";

fn identity(line: &[u8]) -> Option<(EventId, jiff::Timestamp)> {
    // The document BOM was already consumed. A BOM inside the log is data,
    // even though calling the public reader on that line alone would strip it.
    if line.starts_with(BOM) {
        return None;
    }
    if let Some(event) = events::parse(line).pop() {
        return Some((event.id, event.at));
    }

    // Only a future type may use the common envelope without passing the
    // event reader. A malformed known event belongs in the opaque tail.
    // Use Value as the reader does: on repeated keys the last value is visible.
    let value: serde_json::Value = serde_json::from_slice(line).ok()?;
    let record = value.as_object()?;
    let kind = record.get("type")?.as_str()?;
    if matches!(
        kind,
        "created" | "stage" | "state" | "moved" | "archived" | "comment" | "labels"
    ) {
        return None;
    }
    record.get("actor")?.as_str()?;
    let id = record.get("id")?.as_str()?.parse().ok()?;
    let at = record.get("at")?.as_str()?.parse().ok()?;
    Some((id, at))
}

/// Merges three versions of an event log; never a conflict.
pub(crate) fn merge(base: Option<&[u8]>, local: &[u8], remote: &[u8]) -> Merged {
    let mut by_id = BTreeMap::new();
    let mut opaque = BTreeSet::new();
    for bytes in base.into_iter().chain([local, remote]) {
        let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
        for line in bytes.split(|&b| b == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() {
                continue;
            }
            if let Some((id, at)) = identity(line) {
                by_id.insert(id, (at, line));
            } else {
                opaque.insert(line);
            }
        }
    }
    let mut events: Vec<_> = by_id.into_iter().collect();
    events.sort_unstable_by_key(|(id, (at, _))| (*at, *id));
    let mut bytes = Vec::new();
    for line in events.into_iter().map(|(_, (_, line))| line).chain(opaque) {
        if bytes.is_empty() && line.starts_with(BOM) {
            bytes.push(b'\n'); // Keep an opaque line's BOM away from offset zero.
        }
        bytes.extend_from_slice(line);
        bytes.push(b'\n');
    }
    Merged {
        bytes,
        conflicts: Vec::new(),
    }
}
