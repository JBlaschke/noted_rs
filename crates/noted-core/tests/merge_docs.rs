use noted_core::{
    Conflict, DocKind, Merged, Workflow, config::StoreConfig, item::Item, limits::MAX_DOC_BYTES,
    merge3,
};
use serde_json::Value;
use toml::Table;

const ITEM: &[u8] =
    include_bytes!("../../../tests/fixtures/store-basic/items/01M8S1XAQ5Y1WSVDHG0MDZ67K9.md");
const CONFIG: &str = include_str!("../../../tests/fixtures/store-basic/noted.toml");
const WORKFLOW: &str = include_str!("../../../tests/fixtures/store-basic/workflows/simple.toml");
const DAMAGED: &[u8] = include_bytes!(
    "../../../tests/fixtures/store-damaged/items/01M7W4N5KC22H31HE5DX1YX394.events.jsonl"
);

fn whole_conflict(kind: DocKind, base: Option<&[u8]>, local: &[u8], remote: &[u8]) {
    assert_eq!(
        merge3(kind, base, local, remote),
        Merged {
            bytes: remote.to_vec(),
            conflicts: vec![Conflict {
                key: "*".into(),
                local: Some(String::from_utf8_lossy(local).into_owned()),
                remote: Some(String::from_utf8_lossy(remote).into_owned()),
            }]
        }
    );
}

#[test]
fn raw_shortcuts_precede_parsing_and_normalization() {
    let odd = b"\xef\xbb\xbf# comment\r\nx='alternate spelling'";
    for kind in [
        DocKind::Item,
        DocKind::Events,
        DocKind::Config,
        DocKind::Workflow,
        DocKind::BlobMeta,
    ] {
        for (base, local, remote) in [
            (None, &odd[..], &odd[..]),
            (Some(&b"\xff"[..]), odd, &b"\xff"[..]),
            (Some(&b"\xfe"[..]), &b"\xfe"[..], odd),
        ] {
            assert_eq!(
                merge3(kind, base, local, remote),
                Merged {
                    bytes: odd.to_vec(),
                    conflicts: vec![]
                }
            );
        }
    }
    // All three spellings contain an item that would change on normalize().
    let stale = String::from_utf8(ITEM.to_vec())
        .unwrap()
        .replace("state = \"open\"", "state = 'done' # hand edit")
        .replace('\n', "\r\n");
    let r = merge3(DocKind::Item, Some(ITEM), stale.as_bytes(), ITEM);
    assert_eq!(
        r,
        Merged {
            bytes: stale.into_bytes(),
            conflicts: vec![]
        }
    );
}

#[test]
fn item_and_toml_parse_failures_preserve_remote_and_signal_parking() {
    for (kind, good, other) in [
        (DocKind::Item, ITEM, [ITEM, b"text"].concat()),
        (
            DocKind::Workflow,
            WORKFLOW.as_bytes(),
            WORKFLOW.replace("Simple", "Other").into_bytes(),
        ),
        (
            DocKind::Config,
            CONFIG.as_bytes(),
            CONFIG.replace("Cluster notes", "Other").into_bytes(),
        ),
    ] {
        for bad in [&b"\xff"[..], &b"[unclosed"[..]] {
            whole_conflict(kind, Some(bad), good, &other);
            whole_conflict(kind, Some(good), bad, &other);
            whole_conflict(kind, Some(good), &other, bad);
            whole_conflict(kind, None, bad, &other);
        }
    }
}

#[test]
fn ambiguous_item_ids_park_instead_of_discarding_an_entry() {
    let local = [ITEM, b"local"].concat();
    let text = std::str::from_utf8(ITEM).unwrap();
    for (old, new) in [
        ("f6u2ei", "a9r3lo"),
        ("01M8S1XAQ5Y1WSVDHG0MDZ67K9", "00000000000000000000000002"),
    ] {
        let remote = text.replace(old, new);
        assert!(Item::parse(remote.as_bytes()).is_ok());
        whole_conflict(DocKind::Item, Some(ITEM), &local, remote.as_bytes());
    }
}

#[test]
fn oversized_structural_result_is_parked() {
    let text = std::str::from_utf8(ITEM).unwrap();
    let large = "a".repeat(MAX_DOC_BYTES as usize / 2);
    let local = format!("{text}{large}");
    let remote = text.replace("[todo]", &format!("big = '{large}'\n\n[todo]"));
    for side in [&local, &remote] {
        Item::parse(side.as_bytes()).unwrap();
    }
    whole_conflict(
        DocKind::Item,
        Some(ITEM),
        local.as_bytes(),
        remote.as_bytes(),
    );
}

#[test]
fn named_toml_key_cases() {
    use DocKind::{Config, Workflow as Flow};
    type Row<'a> = (
        &'a str,
        DocKind,
        Option<&'a str>,
        &'a str,
        &'a str,
        &'a str,
        &'a [(&'a str, Option<&'a str>, Option<&'a str>)],
    );
    let cases: &[Row] = &[
        (
            "independent scalar keys",
            Flow,
            Some("name='a'\ndescription='b'"),
            "name='l'\ndescription='b'",
            "name='a'\ndescription='r'",
            "name='l'\ndescription='r'",
            &[],
        ),
        (
            "concurrent edits",
            Flow,
            Some("name='a'"),
            "name='l'",
            "name='r'",
            "name='r'",
            &[("name", Some("l"), Some("r"))],
        ),
        (
            "removed against unchanged",
            Flow,
            Some("name='a'\ndescription='b'"),
            "name='a'",
            "name='r'\ndescription='b'",
            "name='r'",
            &[],
        ),
        (
            "edited against removed",
            Flow,
            Some("name='a'\ndescription='b'"),
            "name='a'\ndescription='l'",
            "name='a'",
            "name='a'",
            &[("description", Some("l"), None)],
        ),
        (
            "removed against edited",
            Flow,
            Some("name='a'\ndescription='b'"),
            "name='a'",
            "name='a'\ndescription='r'",
            "name='a'\ndescription='r'",
            &[("description", None, Some("r"))],
        ),
        (
            "concurrent additions without base",
            Config,
            None,
            "name='l'\n[archive]\nmax_bytes=2",
            "name='r'\n[todo]\ndefault_workflow='simple'",
            "name='r'\n[archive]\nmax_bytes=2\n[todo]\ndefault_workflow='simple'",
            &[("name", Some("l"), Some("r"))],
        ),
        (
            "whole config table",
            Config,
            Some("name='a'\n[archive]\nmax_bytes=1\ncommand=[]"),
            "name='a'\n[archive]\nmax_bytes=2\ncommand=[]",
            "name='a'\n[archive]\nmax_bytes=1\ncommand=['test']",
            "name='a'\n[archive]\nmax_bytes=1\ncommand=['test']",
            &[(
                "archive",
                Some("{ command = [], max_bytes = 2 }"),
                Some("{ command = [\"test\"], max_bytes = 1 }"),
            )],
        ),
        (
            "workflow stages are one value",
            Flow,
            Some("name='wf'\n[[stages]]\nname='a'"),
            "name='wf'\n[[stages]]\nname='l'",
            "name='wf'\n[[stages]]\nname='r'",
            "name='wf'\n[[stages]]\nname='r'",
            &[(
                "stages",
                Some("[{ name = \"l\" }, { name = \"Done\" }]"),
                Some("[{ name = \"r\" }, { name = \"Done\" }]"),
            )],
        ),
        (
            "BOM CRLF and equivalent number spelling",
            Config,
            Some("name='a'\n[archive]\nmax_bytes=16"),
            "name='l'\n[archive]\nmax_bytes=0x10",
            "name='a'\n[archive]\nmax_bytes=17",
            "name='l'\n[archive]\nmax_bytes=17",
            &[],
        ),
    ];
    for &(name, kind, b, l, r, expected, texts) in cases {
        let doc = |fields: &str| match kind {
            Config => format!("schema=1\nid='00000000000000000000000001'\n{fields}"),
            Flow => format!("{fields}\n[[stages]]\nname='Done'"),
            _ => unreachable!(),
        };
        let b = b.map(doc);
        let l = format!("\u{feff}{}", doc(l).replace('\n', "\r\n"));
        let r = doc(r);
        let expected = doc(expected);
        let merged = merge3(
            kind,
            b.as_deref().map(str::as_bytes),
            l.as_bytes(),
            r.as_bytes(),
        );
        for bytes in b
            .iter()
            .chain([&l, &r, &expected])
            .map(|s| s.as_bytes())
            .chain([merged.bytes.as_slice()])
        {
            match kind {
                Config => {
                    StoreConfig::parse(bytes).unwrap();
                }
                Flow => {
                    Workflow::parse(bytes).unwrap();
                }
                _ => unreachable!(),
            }
        }
        let parse = |bytes: &[u8]| -> Table { toml::from_slice(bytes).unwrap() };
        assert_eq!(parse(&merged.bytes), parse(expected.as_bytes()), "{name}");
        let conflicts: Vec<_> = texts
            .iter()
            .map(|&(key, l, r)| Conflict {
                key: key.into(),
                local: l.map(str::to_owned),
                remote: r.map(str::to_owned),
            })
            .collect();
        assert_eq!(merged.conflicts, conflicts, "{name}");
    }
}

#[test]
fn workflow_without_surviving_stages_preserves_exact_remote() {
    let local = "name = \"Simple\"\n# stages removed\n";
    let remote = WORKFLOW.replace("\"Simple\"", "'Remote name' # keep spelling");
    assert_eq!(
        Workflow::parse(WORKFLOW.as_bytes()).unwrap().stages.len(),
        1
    );
    assert!(Workflow::parse(local.as_bytes()).is_err());
    assert!(Workflow::parse(b"name='Remote name'").is_err());
    assert_eq!(
        Workflow::parse(remote.as_bytes()).unwrap().name,
        "Remote name"
    );
    whole_conflict(
        DocKind::Workflow,
        Some(WORKFLOW.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
    );
}

#[test]
fn config_with_unknown_archive_key_preserves_exact_remote() {
    let local = format!("{CONFIG}unknown_key = true\n");
    let remote = CONFIG.replace("\"Cluster notes\"", "'Remote name' # keep spelling");
    StoreConfig::parse(CONFIG.as_bytes()).unwrap();
    assert!(StoreConfig::parse(local.as_bytes()).is_err());
    assert!(StoreConfig::parse(format!("{remote}unknown_key = true\n").as_bytes()).is_err());
    assert_eq!(
        StoreConfig::parse(remote.as_bytes()).unwrap().name,
        "Remote name"
    );
    whole_conflict(
        DocKind::Config,
        Some(CONFIG.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
    );
}

#[test]
fn semantic_nan_equality_in_nested_toml() {
    let remote = CONFIG.replace("52428800", "1024");
    let expected = remote.replace("Cluster notes", "Renamed");
    for nan in ["nan", "-nan"] {
        let base = format!("x={{nested=[nan]}}\n{CONFIG}");
        let local = format!(
            "x={{nested=[{nan}]}}\n{}",
            CONFIG.replace("Cluster notes", "Renamed")
        );
        let merged = merge3(
            DocKind::Config,
            Some(base.as_bytes()),
            local.as_bytes(),
            remote.as_bytes(),
        );
        assert!(merged.conflicts.is_empty());
        assert_eq!(
            StoreConfig::parse(&merged.bytes).unwrap(),
            StoreConfig::parse(expected.as_bytes()).unwrap()
        );
    }
}

#[test]
fn extension_table_cannot_turn_into_a_datetime_during_toml_merge() {
    for l in [
        "[extension]\n'$__toml_private_datetime'='2026-01-01'",
        r#"extension=[{"\u0024__toml_private_datetime"='2026-01-01'}]"#,
    ] {
        whole_conflict(DocKind::Config, None, l.as_bytes(), CONFIG.as_bytes());
    }
}

#[test]
fn event_union_that_cannot_fit_a_doc_signals_parking() {
    let event = |n: u8| {
        format!(
            r#"{{"id":"{n:026}","at":"2026-01-01T00:00:00Z","actor":"test","type":"comment","text":"{}"}}"#,
            "x".repeat(MAX_DOC_BYTES as usize / 2)
        )
    };
    whole_conflict(
        DocKind::Events,
        None,
        event(1).as_bytes(),
        event(2).as_bytes(),
    );
}

#[test]
fn events_union_includes_base_and_sorts_by_instant_then_id() {
    let event = |n: u8, at: &str, text: &str| {
        format!(r#"{{"id":"{n:026}","at":"{at}","actor":"test","type":"comment","text":"{text}"}}"#)
    };
    let a = event(1, "2026-01-01T03:00:00+02:00", "a");
    let b = event(2, "2026-01-01T01:00:00Z", "b");
    let c = event(3, "2026-01-01T00:59:59.99Z", "c");
    let duplicate = event(3, "2026-01-02T00:00:00Z", "earlier copy");
    let l = format!("\u{feff}{b}\r\n{duplicate}\n");
    let r = format!("{duplicate}\n{c}");
    let expected = format!("{c}\n{a}\n{b}\n");
    let merged = merge3(
        DocKind::Events,
        Some(a.as_bytes()),
        l.as_bytes(),
        r.as_bytes(),
    );
    assert_eq!(
        merged,
        Merged {
            bytes: expected.into_bytes(),
            conflicts: vec![]
        }
    );
}

#[test]
fn damaged_log_keeps_opaque_lines_future_types_and_extensions() {
    let extension = br#"{"id":"00000000000000000000000001","at":"2026-01-02T00:00:00Z","actor":"test","type":"created","future":{"large":123456789012345678901}}"#;
    let local = [
        extension.as_slice(),
        b"\n\xffinvalid\nthis line is not JSON",
    ]
    .concat();
    let merged = merge3(DocKind::Events, None, &local, DAMAGED);
    let mut expected = Vec::from(extension.as_slice());
    expected.push(b'\n');
    for line in DAMAGED
        .split_inclusive(|&b| b == b'\n')
        .filter(|l| l.starts_with(b"{"))
    {
        expected.extend_from_slice(line);
    }
    expected.extend_from_slice(b"this line is not JSON\n\xffinvalid\n");
    assert_eq!(
        merged,
        Merged {
            bytes: expected,
            conflicts: vec![]
        }
    );
    assert_eq!(noted_core::events::parse(&merged.bytes).len(), 3);
    assert!(
        merged
            .bytes
            .split(|&b| b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
            .any(|v| v["type"] == "renamed")
    );
}

const CREATED: &str = r#"{"id":"00000000000000000000000001","at":"2026-01-01T00:00:00Z","actor":"test","type":"created"}"#;

#[test]
fn malformed_labels_with_the_same_envelope_keep_the_valid_event_and_opaque_bytes() {
    let good = CREATED.replace("\"created\"", r#""labels", "added":["work"], "removed":[]"#);
    for bad in [
        good.replace("[\"work\"]", "[]"),
        good.replace("work", "bad label"),
    ] {
        assert!(noted_core::events::parse(bad.as_bytes()).is_empty());
        for (l, r) in [(&good, &bad), (&bad, &good)] {
            assert_eq!(
                merge3(DocKind::Events, None, l.as_bytes(), r.as_bytes()),
                Merged {
                    bytes: format!("{good}\n{bad}\n").into_bytes(),
                    conflicts: vec![]
                }
            );
        }
    }
}

#[test]
fn malformed_same_id_lines_never_displace_a_readable_event() {
    let reader = noted_core::events::parse;
    let original = reader(CREATED.as_bytes());
    assert_eq!(original.len(), 1);
    for bad in [
        r#"["00000000000000000000000001","2026-01-01T00:00:00Z"]"#.to_owned(),
        CREATED.replace("created", "moved"), // required parent absent
        CREATED.replace("created", "comment"), // required text absent
        CREATED.replace("created", "stage"),
        CREATED.replace("created", "archived"),
        CREATED.replace("created", "state"),
        CREATED.replace(r#""actor":"test","#, ""),
        CREATED
            .replace("created", "future")
            .replace(r#""actor":"test""#, r#""actor":42"#),
        CREATED.replace(r#""type":"created""#, r#""type":null"#),
    ] {
        assert!(reader(bad.as_bytes()).is_empty(), "{bad}");
        for (l, r) in [(CREATED, bad.as_str()), (bad.as_str(), CREATED)] {
            let merged = merge3(DocKind::Events, None, l.as_bytes(), r.as_bytes());
            assert!(merged.conflicts.is_empty());
            assert_eq!(merged.bytes, format!("{CREATED}\n{bad}\n").as_bytes());
            assert_eq!(reader(&merged.bytes), original, "{bad}");
        }
    }
}

#[test]
fn duplicate_json_keys_use_the_readers_last_id_and_timestamp() {
    let second = CREATED.replace("00000000000000000000000001", "00000000000000000000000002");
    let remote = r#"{ "type":"created","actor":"remote","id":"00000000000000000000000002","id":"00000000000000000000000001","at":"2026-01-01T00:00:00Z","at":"2026-01-01T00:00:00.123Z","future_key":123456789012345678901 }"#;
    let local = format!("{CREATED}\n{second}\n");
    let merged = merge3(DocKind::Events, None, local.as_bytes(), remote.as_bytes());
    assert!(merged.conflicts.is_empty());
    assert_eq!(merged.bytes, format!("{second}\n{remote}\n").as_bytes());
    let events = noted_core::events::parse(&merged.bytes);
    assert_eq!(events.len(), 2);
    assert_ne!(events[0].id, events[1].id);
    assert_eq!(events[1], noted_core::events::parse(remote.as_bytes())[0]);
    assert_eq!(events[1].at.to_string(), "2026-01-01T00:00:00.123Z");
    assert_eq!(events[1].id.to_string(), "00000000000000000000000001");
}

#[test]
fn unknown_event_types_participate_in_union_with_their_original_lines() {
    let old = CREATED
        .replace("created", "new_type")
        .replace("00000000000000000000000001", "00000000000000000000000002");
    let future = r#"{ "id":"00000000000000000000000001","id":"00000000000000000000000002","at":"2025-12-31T23:59:59Z","actor":"test","type":"new_type","extension":{"n":123456789012345678901} }"#;
    let local = format!("{old}\r\n{CREATED}\r\n");
    let merged = merge3(DocKind::Events, None, local.as_bytes(), future.as_bytes());
    assert!(merged.conflicts.is_empty());
    assert_eq!(merged.bytes, format!("{future}\n{CREATED}\n").as_bytes());
    assert_eq!(
        noted_core::events::parse(&merged.bytes),
        noted_core::events::parse(CREATED.as_bytes())
    );
}

#[test]
fn opaque_bom_line_stays_unreadable_at_start_of_union() {
    let local = format!("\n\u{feff}{CREATED}\n");
    assert!(noted_core::events::parse(local.as_bytes()).is_empty());
    let merged = merge3(DocKind::Events, None, local.as_bytes(), b"");
    assert!(merged.conflicts.is_empty());
    assert_eq!(merged.bytes, local.as_bytes());
    assert!(noted_core::events::parse(&merged.bytes).is_empty());
}

#[test]
fn immutable_blob_meta_uses_remote_bytes_without_decoding() {
    for base in [None, Some(&b"base"[..])] {
        assert_eq!(
            merge3(DocKind::BlobMeta, base, b"local", b"\xff"),
            Merged {
                bytes: vec![0xff],
                conflicts: vec![]
            }
        );
    }
}
