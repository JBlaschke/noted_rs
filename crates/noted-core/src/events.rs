//! The event log of an item: `items/<ULID>.events.jsonl`, one JSON object per line (§4.6).

use serde::{Deserialize, Serialize};

use crate::id::ItemId;
use crate::item::is_tag;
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
    /// Labels added to and removed from an item.
    Labels {
        added: Vec<String>,
        removed: Vec<String>,
    },
}

impl Event {
    /// An event with a fresh id and the current time.
    pub fn new(kind: EventKind, actor: &str) -> Event {
        Event {
            id: ItemId::generate(),
            at: whole_seconds(jiff::Timestamp::now()),
            actor: actor.to_string(),
            kind,
        }
    }

    /// The event as one JSON line, with the final newline.
    pub fn to_line(&self) -> String {
        let mut event = Event {
            at: whole_seconds(self.at),
            ..self.clone()
        };
        if let EventKind::Labels { added, removed } = &mut event.kind {
            added.sort_unstable();
            removed.sort_unstable();
        }
        // Every field is a string or a plain enum, so the encoding cannot fail.
        let mut line = serde_json::to_string(&event).unwrap_or_default();
        line.push('\n');
        line
    }
}

/// The time of an event is written in whole seconds (§4.6).
fn whole_seconds(at: jiff::Timestamp) -> jiff::Timestamp {
    jiff::Timestamp::from_second(at.as_second()).unwrap_or(at)
}

/// Reads an event log. Lines that do not parse and events of an unknown type are skipped.
pub fn parse(bytes: &[u8]) -> Vec<Event> {
    let bytes = bytes.strip_prefix(&[0xEF_u8, 0xBB, 0xBF]).unwrap_or(bytes);
    bytes
        .split(|&b| b == b'\n')
        .filter_map(decode_line)
        .collect()
}

/// One line of a log; `None` when it is blank, not UTF-8 or not a known event.
fn decode_line(raw: &[u8]) -> Option<Event> {
    let text = std::str::from_utf8(raw).ok()?;
    let text = text.strip_suffix('\r').unwrap_or(text);
    if text.trim().is_empty() {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    if object.get("type")?.as_str()? == "moved" && !object.contains_key("parent") {
        return None;
    }
    let event: Event = serde_json::from_value(value).ok()?;
    if let EventKind::Labels { added, removed } = &event.kind
        && ((added.is_empty() && removed.is_empty())
            || added.iter().chain(removed).any(|name| !is_tag(name)))
    {
        return None;
    }
    Some(event)
}

/// The log `existing` with `event` appended as its last line.
pub fn append(existing: &[u8], event: &Event) -> Vec<u8> {
    let mut out = existing.to_vec();
    if matches!(out.last(), Some(&last) if last != b'\n') {
        out.push(b'\n');
    }
    out.extend_from_slice(event.to_line().as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::str::FromStr;

    use super::*;

    const CREATED: &str = r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"created"}"#;
    const COMMENT: &str = r#"{"id":"01M9FKMDNYB9JK0R0Z74JXP231","at":"2026-12-10T09:13:00Z","actor":"sam","type":"comment","text":"hi"}"#;

    fn ts(text: &str) -> jiff::Timestamp {
        text.parse().unwrap()
    }

    fn event(kind: EventKind) -> Event {
        Event {
            id: ItemId::from_parts(1_765_790_000_000, 7),
            at: ts("2026-12-14T09:45:00Z"),
            actor: "jo@laptop".to_string(),
            kind,
        }
    }

    fn type_name(event: &Event) -> &'static str {
        match event.kind {
            EventKind::Created => "created",
            EventKind::Stage { .. } => "stage",
            EventKind::State { .. } => "state",
            EventKind::Moved { .. } => "moved",
            EventKind::Archived { .. } => "archived",
            EventKind::Comment { .. } => "comment",
            EventKind::Labels { .. } => "labels",
        }
    }

    #[test]
    fn round_trip_per_kind() {
        let mut kinds = vec![
            EventKind::Created,
            EventKind::State {
                from: TodoState::Open,
                to: TodoState::Cancelled,
            },
            EventKind::Moved {
                parent: Some(ItemId::from_parts(1_765_790_000_000, 8)),
            },
            EventKind::Moved { parent: None },
            EventKind::Archived {
                resource: "r8c1dn".to_string(),
            },
            EventKind::Comment {
                text: "still to do".to_string(),
            },
        ];
        for to in [
            StageStatus::NotStarted,
            StageStatus::InProgress,
            StageStatus::Blocked,
            StageStatus::Done,
            StageStatus::Skipped,
        ] {
            kinds.push(EventKind::Stage {
                stage: "k3f9qz".to_string(),
                from: StageStatus::NotStarted,
                to,
            });
        }
        for kind in kinds {
            let e = event(kind);
            assert_eq!(parse(e.to_line().as_bytes()), vec![e]);
        }
    }

    #[test]
    fn writes_the_compact_form_of_section_4_6() {
        let e = Event {
            id: ItemId::from_str("01M9SZ1WGK865CG540EKAWB913").unwrap(),
            at: ts("2026-12-14T09:45:00Z"),
            actor: "jo@laptop".to_string(),
            kind: EventKind::Stage {
                stage: "k3f9qz".to_string(),
                from: StageStatus::NotStarted,
                to: StageStatus::Done,
            },
        };
        assert_eq!(
            e.to_line(),
            "{\"id\":\"01M9SZ1WGK865CG540EKAWB913\",\"at\":\"2026-12-14T09:45:00Z\",\"actor\":\"jo@laptop\",\"type\":\"stage\",\"stage\":\"k3f9qz\",\"from\":\"not_started\",\"to\":\"done\"}\n"
        );
    }

    #[test]
    fn time_is_written_in_whole_seconds() {
        let mut e = event(EventKind::Created);
        e.at = ts("2026-12-14T09:45:00.5Z");
        let line = e.to_line();
        assert!(line.contains("\"at\":\"2026-12-14T09:45:00Z\""), "{line}");
    }

    #[test]
    fn text_stays_on_one_line() {
        let text =
            "two\nlines\r\nquote \" back \\ tab\t bell\u{7} nul\u{0} emoji 🎉 sep\u{2028} end";
        let e = event(EventKind::Comment {
            text: text.to_string(),
        });
        let line = e.to_line();
        assert_eq!(line.matches('\n').count(), 1);
        assert!(line.ends_with("}\n"));
        assert_eq!(parse(line.as_bytes()), vec![e]);
    }

    #[test]
    fn new_gives_fresh_ids_and_the_current_time() {
        let before = jiff::Timestamp::now();
        let a = Event::new(EventKind::Created, "jo@laptop");
        let b = Event::new(EventKind::Created, "jo@laptop");
        let after = jiff::Timestamp::now();
        assert_ne!(a.id, b.id);
        assert!(a.at.as_second() >= before.as_second());
        assert!(a.at <= after);
        assert_eq!(a.at.subsec_nanosecond(), 0);
        assert_eq!(parse(a.to_line().as_bytes()), vec![a]);
    }

    #[test]
    fn labels_line_without_a_payload_keeps_the_rest_of_the_log_readable() {
        let invalid = CREATED.replace("\"created\"", "\"labels\"");
        let log = format!("{CREATED}\n{invalid}\n{COMMENT}\n");
        let events = parse(log.as_bytes());
        assert_eq!(
            events.iter().map(type_name).collect::<Vec<_>>(),
            ["created", "comment"]
        );
    }

    #[test]
    fn labels_use_sorted_arrays_and_skip_an_empty_delta() {
        let mut e = event(EventKind::Labels {
            added: vec!["z".into(), "a".into()],
            removed: vec!["y".into(), "b".into()],
        });
        let line = e.to_line();
        assert!(
            line.ends_with(
                "\"type\":\"labels\",\"added\":[\"a\",\"z\"],\"removed\":[\"b\",\"y\"]}\n"
            )
        );
        assert_eq!(parse(line.as_bytes())[0].to_line(), line);
        e.kind = EventKind::Labels {
            added: vec![],
            removed: vec![],
        };
        assert!(parse(e.to_line().as_bytes()).is_empty());
    }

    #[test]
    fn invalid_label_names_skip_the_whole_record_and_keep_its_neighbors() {
        let mut log = format!("{CREATED}\n");
        let too_long = "a".repeat(crate::limits::MAX_TAG_CHARS + 1);
        for (added, removed) in [
            (vec!["not a label"], vec![]),
            (vec![], vec!["_bad"]),
            (vec!["good", "BAD"], vec!["old"]),
            (vec!["new"], vec!["old", &too_long]),
        ] {
            let invalid = event(EventKind::Labels {
                added: added.into_iter().map(String::from).collect(),
                removed: removed.into_iter().map(String::from).collect(),
            });
            log.push_str(&invalid.to_line());
        }
        let valid = event(EventKind::Labels {
            added: vec!["0".into(), "a".repeat(crate::limits::MAX_TAG_CHARS)],
            removed: vec!["a-b_c".into()],
        });
        log.push_str(&valid.to_line());
        log.push_str(COMMENT);
        let expected = [
            parse(CREATED.as_bytes()),
            vec![valid],
            parse(COMMENT.as_bytes()),
        ]
        .concat();
        assert_eq!(parse(log.as_bytes()), expected);
    }

    #[test]
    fn skips_broken_and_unknown_lines() {
        let renamed = r#"{"id":"01M7W57FJZ4NAJV2GPGBHZNKZE","at":"2026-11-20T09:40:00Z","actor":"jo@laptop","type":"renamed","title":"x"}"#;
        let log = format!("{CREATED}\nthis is not JSON\n{renamed}\n{COMMENT}\n");
        let events = parse(log.as_bytes());
        assert_eq!(
            events.iter().map(type_name).collect::<Vec<_>>(),
            ["created", "comment"]
        );
    }

    #[test]
    fn skips_lines_that_are_not_valid_events() {
        let bad = [
            "[]",
            "42",
            "\"text\"",
            "null",
            "{not json",
            "",
            "   \t ",
            r#"{"at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"created"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","actor":"jo@laptop","type":"created"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","type":"created"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop"}"#,
            r#"{"id":"nope","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"created"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":5,"actor":"jo@laptop","type":"created"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"yesterday","actor":"jo@laptop","type":"created"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":7}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"renamed"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"stage","stage":"k3f9qz","from":"bogus","to":"done"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"stage","stage":7,"from":"not_started","to":"done"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"state","from":"open"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"moved"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"archived"}"#,
            r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"comment","text":null}"#,
        ];
        for line in bad {
            let log = format!("{CREATED}\n{line}\n{COMMENT}\n");
            let events = parse(log.as_bytes());
            assert_eq!(
                events.iter().map(type_name).collect::<Vec<_>>(),
                ["created", "comment"],
                "{line}"
            );
        }
    }

    #[test]
    fn skips_invalid_utf8_without_touching_neighbours() {
        let mut log = format!("{CREATED}\n").into_bytes();
        log.extend_from_slice(b"\xff\xfe{\"type\":\"comment\"}\n");
        log.extend_from_slice(COMMENT.as_bytes());
        log.push(b'\n');
        assert_eq!(parse(&log).len(), 2);
    }

    #[test]
    fn moved_without_parent_key_is_skipped_and_null_parent_is_kept() {
        let no_key = r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"moved"}"#;
        let null = r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"moved","parent":null}"#;
        assert!(parse(no_key.as_bytes()).is_empty());
        let events = parse(null.as_bytes());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, EventKind::Moved { parent: None });
    }

    #[test]
    fn extra_keys_of_a_known_type_are_ignored() {
        let line = r#"{"id":"01M6PDACK9YRYCKNR64J5VH29G","at":"2026-11-05T17:50:15Z","actor":"jo@laptop","type":"created","note":"extra"}"#;
        assert_eq!(parse(line.as_bytes()).len(), 1);
    }

    #[test]
    fn line_endings_blank_lines_and_bom() {
        assert!(parse(b"").is_empty());
        assert!(parse(b"\n\n").is_empty());
        assert_eq!(
            parse(format!("{CREATED}\r\n{COMMENT}\r\n").as_bytes()).len(),
            2
        );
        assert_eq!(parse(format!("{CREATED}\n{COMMENT}").as_bytes()).len(), 2);
        assert_eq!(
            parse(format!("\n{CREATED}\n\n   \n{COMMENT}\n\n").as_bytes()).len(),
            2
        );
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(format!("{CREATED}\n{COMMENT}\n").as_bytes());
        assert_eq!(parse(&bom).len(), 2);
    }

    #[test]
    fn append_to_an_empty_log() {
        let e = event(EventKind::Created);
        let log = append(b"", &e);
        assert_eq!(log, e.to_line().into_bytes());
        assert_eq!(parse(&log), vec![e]);
    }

    #[test]
    fn append_adds_the_missing_newline() {
        let e = event(EventKind::Created);
        let log = append(CREATED.as_bytes(), &e);
        assert_eq!(log, format!("{CREATED}\n{}", e.to_line()).into_bytes());
        assert_eq!(parse(&log).len(), 2);
    }

    #[test]
    fn append_after_a_final_newline_adds_no_blank_line() {
        let e = event(EventKind::Created);
        let existing = format!("{CREATED}\n");
        let log = append(existing.as_bytes(), &e);
        assert_eq!(log, format!("{CREATED}\n{}", e.to_line()).into_bytes());
    }

    #[test]
    fn append_twice_keeps_both_events_in_order() {
        let a = event(EventKind::Created);
        let b = event(EventKind::Comment {
            text: "second".to_string(),
        });
        let log = append(&append(b"", &a), &b);
        assert_eq!(log, format!("{}{}", a.to_line(), b.to_line()).into_bytes());
        assert_eq!(parse(&log), vec![a, b]);
    }

    #[test]
    fn append_keeps_lines_that_parse_skips() {
        let existing = b"not JSON from a newer version";
        let e = event(EventKind::Created);
        let log = append(existing, &e);
        assert!(log.starts_with(existing));
        assert_eq!(parse(&log), vec![e]);
    }

    fn fixture_logs(store: &str) -> Vec<(String, Vec<u8>)> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(store)
            .join("items");
        let mut logs = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name.ends_with(".events.jsonl") {
                logs.push((name, std::fs::read(&path).unwrap()));
            }
        }
        logs.sort();
        logs
    }

    #[test]
    fn store_basic_logs_match_the_readme_and_round_trip() {
        let logs = fixture_logs("store-basic");
        assert_eq!(logs.len(), 7);
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for (name, bytes) in &logs {
            let lines: Vec<&[u8]> = bytes.split_inclusive(|&b| b == b'\n').collect();
            let events = parse(bytes);
            assert_eq!(events.len(), lines.len(), "{name}");
            for (line, event) in lines.iter().zip(&events) {
                assert_eq!(event.to_line().as_bytes(), *line, "{name}");
                *counts.entry(type_name(event)).or_default() += 1;
            }
        }
        let counts: Vec<(&str, usize)> = counts.into_iter().collect();
        assert_eq!(
            counts,
            vec![
                ("archived", 1),
                ("comment", 1),
                ("created", 7),
                ("moved", 1),
                ("stage", 13),
                ("state", 2),
            ]
        );
    }

    #[test]
    fn store_damaged_log_loses_two_lines() {
        let logs = fixture_logs("store-damaged");
        assert_eq!(logs.len(), 1);
        let bytes = &logs[0].1;
        assert_eq!(
            bytes
                .split(|&b| b == b'\n')
                .filter(|l| !l.is_empty())
                .count(),
            4
        );
        let events = parse(bytes);
        assert_eq!(
            events.iter().map(type_name).collect::<Vec<_>>(),
            ["created", "comment"]
        );
    }
}
