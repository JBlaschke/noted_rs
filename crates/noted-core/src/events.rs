//! The event log of an item: `items/<ULID>.events.jsonl`, one JSON object per line (§4.6).

// Stub of WP-00: WP-15 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use serde::{Deserialize, Serialize};

use crate::id::ItemId;
use crate::todo::{StageStatus, TodoState};

/// The id of an event: a ULID, like an item id.
pub type EventId = ItemId;

/// One line of an event log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// The id of the event; the merge of two logs is the union by this id.
    pub id: EventId,
    /// When it happened.
    pub at: jiff::Timestamp,
    /// Who did it, for example `johannes@laptop`.
    pub actor: String,
    /// What happened: the `type` key and the keys that belong to it.
    #[serde(flatten)]
    pub kind: EventKind,
}

/// What an event records. The JSON key `type` holds the variant name in snake case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    /// The item was created.
    Created,
    /// A stage changed its status.
    Stage {
        /// The stage id.
        stage: String,
        /// The status before.
        from: StageStatus,
        /// The status after.
        to: StageStatus,
    },
    /// The state of the todo changed.
    State {
        /// The state before.
        from: TodoState,
        /// The state after.
        to: TodoState,
    },
    /// The item got a new parent; `null` when it became a root item.
    Moved {
        /// The new parent.
        parent: Option<ItemId>,
    },
    /// A resource was archived.
    Archived {
        /// The resource id.
        resource: String,
    },
    /// A free-text remark.
    Comment {
        /// The text.
        text: String,
    },
}

impl Event {
    /// An event with a fresh id and the current time.
    pub fn new(kind: EventKind, actor: &str) -> Event {
        todo!()
    }

    /// The event as one JSON line, with the final newline.
    pub fn to_line(&self) -> String {
        todo!()
    }
}

/// Reads an event log. Lines that do not parse and events of an unknown type are skipped.
pub fn parse(bytes: &[u8]) -> Vec<Event> {
    todo!()
}

/// The log `existing` with `event` appended as its last line.
pub fn append(existing: &[u8], event: &Event) -> Vec<u8> {
    todo!()
}
