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
    let original = noted_core::events::parse(good.as_bytes());
    assert_eq!(original.len(), 1);
    for bad in [
        good.replace("[\"work\"]", "[]"),
        good.replace("work", "bad label"),
    ] {
        assert!(noted_core::events::parse(bad.as_bytes()).is_empty());
        for (l, r) in [(&good, &bad), (&bad, &good)] {
            let merged = merge3(DocKind::Events, None, l.as_bytes(), r.as_bytes());
            assert_eq!(noted_core::events::parse(&merged.bytes), original);
            assert_eq!(
                merged,
                Merged {
                    bytes: format!("{good}\n{bad}\n").into_bytes(),
                    conflicts: vec![]
                }
            );
        }
        // An unchanged remote keeps the malformed line exactly, without even adding LF.
        assert_eq!(
            merge3(
                DocKind::Events,
                Some(good.as_bytes()),
                bad.as_bytes(),
                good.as_bytes()
            ),
            Merged {
                bytes: bad.into_bytes(),
                conflicts: vec![]
            }
        );
    }
    let future = CREATED.replace("created", "future");
    for (l, r) in [(&future, &good), (&good, &future)] {
        assert_eq!(
            merge3(DocKind::Events, None, l.as_bytes(), r.as_bytes()),
            Merged {
                bytes: format!("{r}\n").into_bytes(),
                conflicts: vec![]
            }
        );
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

// A complete, separately specified TOML result in the structural writer's spelling.
fn canonical(text: &str) -> Vec<u8> {
    toml::to_string(&toml::from_str::<Table>(text).unwrap())
        .unwrap()
        .into_bytes()
}

fn assert_toml(
    kind: DocKind,
    base: Option<&str>,
    local: &str,
    remote: &str,
    expected: &str,
    conflicts: Vec<Conflict>,
) {
    let result = merge3(
        kind,
        base.map(str::as_bytes),
        local.as_bytes(),
        remote.as_bytes(),
    );
    assert_eq!(result.conflicts, conflicts);
    let expected = match kind {
        DocKind::Workflow => Workflow::parse(expected.as_bytes()).unwrap().to_bytes(),
        _ => canonical(expected),
    };
    assert_eq!(result.bytes, expected);
}

fn conflict(key: &str, local: Option<&str>, remote: Option<&str>) -> Conflict {
    Conflict {
        key: key.into(),
        local: local.map(str::to_owned),
        remote: remote.map(str::to_owned),
    }
}

fn config(fields: &str) -> String {
    format!("id='00000000000000000000000001'\nname='sample'\nschema=2\n{fields}")
}

#[test]
fn label_definitions_merge_by_name_then_by_optional_field() {
    let base = config("");
    let work = config("[labels.work]\ncolor='#123abc'");
    let home = config("[labels.home]");
    assert_toml(
        DocKind::Config,
        Some(&base),
        &work,
        &home,
        &format!("{work}\n[labels.home]"),
        vec![],
    );
    let text = config("[labels.work]\ndescription='Desk'");
    let both = format!("{work}\ndescription='Desk'");
    assert_toml(DocKind::Config, Some(&base), &work, &text, &both, vec![]);
    // Independent optional-field removals retain the definition itself.
    assert_toml(
        DocKind::Config,
        Some(&both),
        &work,
        &text,
        &config("[labels.work]"),
        vec![],
    );
    let recolored = both.replace("#123abc", "#ffffff");
    assert_toml(
        DocKind::Config,
        Some(&base),
        &work,
        &recolored,
        &recolored,
        vec![conflict(
            "labels.work.color",
            Some("#123abc"),
            Some("#ffffff"),
        )],
    );
    assert_eq!(
        work.as_bytes(),
        b"id='00000000000000000000000001'\nname='sample'\nschema=2\n[labels.work]\ncolor='#123abc'"
    );
    assert_toml(
        DocKind::Config,
        Some(&both),
        &text,
        &recolored,
        &recolored,
        vec![conflict("labels.work.color", None, Some("#ffffff"))],
    );
    for (l, r) in [(&base, &recolored), (&recolored, &base)] {
        assert_toml(DocKind::Config, Some(&both), l, r, &recolored, vec![]);
    }
}

#[test]
fn offline_label_rename_leaves_a_new_carrier_with_the_old_name() {
    let base = config("[labels.lab]\ndescription='Desk'");
    let local = base.replace("labels.lab", "labels.work");
    let remote = format!("{base}\n# phone");
    assert_toml(
        DocKind::Config,
        Some(&base),
        &local,
        &remote,
        &local,
        vec![],
    );
    let carrier =
        include_str!("../../../tests/fixtures/store-v12/items/01M8RQKZA00000000000000008.md")
            .replace("\"todo\"]", "\"lab\"]");
    let new_name = carrier.replace("\"lab\"]", "\"work\"]");
    let other =
        include_str!("../../../tests/fixtures/store-v12/items/01M8RQKXBG0000000000000006.md");
    let new_carrier = other.replace("created =", "tags = [\"lab\"]\ncreated =");
    for (b, l, r, expected) in [
        (&*carrier, &*new_name, &*carrier, &*new_name),
        (other, other, &*new_carrier, &*new_carrier),
    ] {
        assert_eq!(
            merge3(
                DocKind::Item,
                Some(b.as_bytes()),
                l.as_bytes(),
                r.as_bytes()
            ),
            Merged {
                bytes: expected.as_bytes().to_vec(),
                conflicts: vec![]
            }
        );
    }
    assert_eq!(Item::parse(new_name.as_bytes()).unwrap().tags, ["work"]);
    assert_eq!(Item::parse(new_carrier.as_bytes()).unwrap().tags, ["lab"]);
}

#[test]
fn board_lead_applies_shared_reorders_removals_and_additions() {
    fn board(columns: &str) -> String {
        if columns.is_empty() {
            return config("");
        }
        let list: Vec<_> = columns.split_whitespace().collect();
        config(&format!("[board]\ncolumns={list:?}"))
    }
    for (b, l, r, expected, clash) in [
        ("todo", "todo lab", "todo ops", "todo ops lab", false),
        ("todo", "todo lab", "todo lab", "todo lab", false),
        ("a b c", "a c", "a b c x", "a c x", false),
        ("a b c", "a b c x", "a c", "a c x", false),
        ("a b c", "c a b x", "a b c y", "c a b x y", false),
        ("a b c", "a b c x", "c a b y", "c a b y x", false),
        ("a b c", "c a b x", "c a b y", "c a b y x", false),
        ("a b c d e", "c b a d x", "b a c e y", "b a c y x", true),
        ("a b", "a", "b", "", false),
    ] {
        let base = board(b);
        let local = format!("# laptop\r\n{}", board(l));
        let remote = format!("# phone\n{}", board(r));
        let conflicts = if clash {
            // Exact local config retained by the caller, including its CRLF comment.
            assert_eq!(local.as_bytes(), b"# laptop\r\nid='00000000000000000000000001'\nname='sample'\nschema=2\n[board]\ncolumns=[\"c\", \"b\", \"a\", \"d\", \"x\"]");
            vec![conflict(
                "board.columns",
                Some(r#"["c", "b", "a", "d", "x"]"#),
                Some(r#"["b", "a", "c", "e", "y"]"#),
            )]
        } else {
            vec![]
        };
        assert_toml(
            DocKind::Config,
            Some(&base),
            &local,
            &remote,
            &board(expected),
            conflicts,
        );
    }
}

#[test]
fn structural_schema_takes_max_but_both_shortcuts_keep_a_lower_marker() {
    let base = config("");
    let lowered = format!(
        "# exact v1 spelling\r\n{}",
        base.replace("schema=2", "schema=1")
    );
    let edited = base.replace("sample", "renamed");
    for (l, r) in [(&lowered, &edited), (&edited, &lowered)] {
        assert_toml(DocKind::Config, Some(&base), l, r, &edited, vec![]);
    }
    for (l, r) in [(&lowered, &base), (&base, &lowered)] {
        assert_eq!(
            merge3(
                DocKind::Config,
                Some(base.as_bytes()),
                l.as_bytes(),
                r.as_bytes()
            ),
            Merged {
                bytes: lowered.as_bytes().to_vec(),
                conflicts: vec![]
            }
        );
    }
}

fn workflow(stages: &[&str]) -> String {
    let mut doc = "name='example'\n".to_string();
    for stage in stages {
        doc.push_str(&format!("[[stages]]\n{stage}\n"));
    }
    doc
}

const A: &str = "id='a'\nname='First'";
const B: &str = "id='b'\nname='Second'";
const C: &str = "id='c'\nname='Third'";

#[test]
fn identified_workflow_stages_merge_fields_sets_and_sync3_order() {
    let stage = |name: &str, needs: &str, text: &str| {
        format!("id='d'\nname='{name}'\nneeds=[{needs}]\ndescription='''{text}'''")
    };
    let base = workflow(&[A, B, C, &stage("Last", "'a'", "one\nmiddle\nend")]);
    let local = workflow(&[B, A, C, &stage("Renamed", "'b'", "laptop\nmiddle\nend")]);
    let remote = workflow(&[
        A,
        B,
        "id='x'\nname='Extra'",
        C,
        &stage("Last", "'a','c'", "one\nmiddle\nphone"),
    ]);
    let expected = workflow(&[
        B,
        A,
        "id='x'\nname='Extra'",
        C,
        &stage("Renamed", "'b','c'", "laptop\nmiddle\nphone"),
    ]);
    assert_toml(
        DocKind::Workflow,
        Some(&base),
        &local,
        &remote,
        &expected,
        vec![],
    );
    let remote = remote
        .replace("'Last'", "'Other'")
        .replace("one\nmiddle\nphone", "phone\nmiddle\nend");
    let expected = expected
        .replace("'Renamed'", "'Other'")
        .replace("laptop\nmiddle\nphone", "phone\nmiddle\nend");
    assert_toml(
        DocKind::Workflow,
        Some(&base),
        &local,
        &remote,
        &expected,
        vec![
            conflict("stages[d].name", Some("Renamed"), Some("Other")),
            conflict(
                "stages[d].description",
                Some("laptop\nmiddle\nend"),
                Some("phone\nmiddle\nend"),
            ),
        ],
    );

    assert_toml(
        DocKind::Workflow,
        None,
        &workflow(&[A]),
        &workflow(&[B]),
        &workflow(&[B, A]),
        vec![],
    );
    let local = workflow(&[B, A, C]);
    let remote = workflow(&[A, C, B]);
    assert_toml(
        DocKind::Workflow,
        Some(&workflow(&[A, B, C])),
        &local,
        &remote,
        &remote,
        vec![conflict("stages.order", Some("b, a, c"), Some("a, c, b"))],
    );
}

#[test]
fn any_idless_workflow_stage_keeps_the_entire_stages_array_atomic() {
    for idless in 0..3 {
        let mut docs = [
            workflow(&[A, B]),
            workflow(&[A, "id='b'\nname='Laptop'"]),
            workflow(&["id='a'\nname='Phone'", B]),
        ];
        docs[idless] = docs[idless].replace("id='a'\n", "");
        let [base, local, remote] = docs;
        let array = |s: &str| toml::from_str::<Table>(s).unwrap()["stages"].to_string();
        assert_toml(
            DocKind::Workflow,
            Some(&base),
            &local,
            &remote,
            &remote,
            vec![conflict(
                "stages",
                Some(&array(&local)),
                Some(&array(&remote)),
            )],
        );
    }
}

#[test]
fn an_atomically_selected_workflow_array_still_writes_sorted_needs() {
    let base = workflow(&[A, B, "name='No id'"]);
    let local = format!("# laptop\n{base}").replace("No id", "Laptop");
    let remote = workflow(&[A, B, "name='Phone'\nneeds=['b','a']"]);
    let array = |s: &str| toml::from_str::<Table>(s).unwrap()["stages"].to_string();
    let merged = merge3(
        DocKind::Workflow,
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
    );
    assert_eq!(
        merged.conflicts,
        [conflict(
            "stages",
            Some(&array(&local)),
            Some(&array(&remote))
        )]
    );
    assert_eq!(merged.bytes, b"name = \"example\"\n\n[[stages]]\nid = \"a\"\nname = \"First\"\n\n[[stages]]\nid = \"b\"\nname = \"Second\"\n\n[[stages]]\nname = \"Phone\"\nneeds = [\"a\", \"b\"]\n");
    whole_conflict(
        DocKind::Workflow,
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.replace("'b','a'", "'b','b'").as_bytes(),
    );
}

#[test]
fn invalid_workflow_graph_or_ambiguous_identity_returns_one_whole_doc_conflict() {
    let base = workflow(&[A, B]);
    let local = format!(
        "# laptop\r\n{}",
        workflow(&[A, &format!("{B}\nneeds=['a']")])
    );
    for remote in [
        workflow(&[B]),
        workflow(&[&format!("{A}\nneeds=['b']"), B]),
        workflow(&[A, A]),
    ] {
        whole_conflict(
            DocKind::Workflow,
            Some(base.as_bytes()),
            local.as_bytes(),
            remote.as_bytes(),
        );
    }
    let unknown_field = format!("{local}typo = 'keep my bytes'\n");
    whole_conflict(
        DocKind::Workflow,
        Some(base.as_bytes()),
        unknown_field.as_bytes(),
        base.replace("First", "New name").as_bytes(),
    );
}

#[test]
fn raw_shortcuts_retain_even_oversized_non_utf8_input() {
    let oversized = vec![0xff; MAX_DOC_BYTES as usize + 1];
    for kind in [
        DocKind::Item,
        DocKind::Config,
        DocKind::Workflow,
        DocKind::Events,
    ] {
        for (l, r) in [
            (oversized.as_slice(), &b"x"[..]),
            (b"x", oversized.as_slice()),
            (&oversized, &oversized),
        ] {
            let result = merge3(kind, Some(b"x"), l, r);
            assert!(result.conflicts.is_empty());
            assert_eq!(result.bytes, oversized);
        }
    }
}

#[test]
fn canonical_expansion_past_the_byte_limit_parks_the_original_doc() {
    let base = std::str::from_utf8(ITEM).unwrap();
    let array = vec!["1"; 256].join(",");
    let compact = base.replace("[todo]", &format!("extra=[{array}]\n\n[todo]"));
    let local = format!(
        "{compact}{}",
        "x".repeat(MAX_DOC_BYTES as usize - compact.len())
    );
    let remote = base.replacen("title = \"", "title = \"R", 1);
    assert!(Item::parse(local.as_bytes()).unwrap().to_bytes().len() as u64 > MAX_DOC_BYTES);
    whole_conflict(
        DocKind::Item,
        Some(ITEM),
        local.as_bytes(),
        remote.as_bytes(),
    );
}

#[test]
fn merged_columns_can_exceed_the_ops_count_bound() {
    let list: Vec<_> = (0..noted_core::limits::MAX_BOARD_COLUMNS)
        .map(|i| format!("c{i}"))
        .collect();
    let local = config(&format!("[board]\ncolumns={list:?}"));
    let remote = config("[board]\ncolumns=['extra']");
    let mut expected = list;
    expected.insert(0, "extra".into());
    assert_toml(
        DocKind::Config,
        Some(&config("")),
        &local,
        &remote,
        &config(&format!("[board]\ncolumns={expected:?}")),
        vec![],
    );
}

#[derive(Clone, Copy)]
enum TextField {
    Stage,
    Resource,
    Description,
    Body,
}

const NOTE_FIELDS: [TextField; 3] = [
    TextField::Stage,
    TextField::Resource,
    TextField::Description,
];

impl TextField {
    fn doc(self, text: Option<&str>) -> Vec<u8> {
        let text = text.map(str::to_owned);
        if let Self::Description = self {
            let mut flow = Workflow::simple();
            flow.stages[0].id = Some("first".into());
            flow.stages[0].description = text;
            return flow.to_bytes();
        }
        let mut item = Item::parse(include_bytes!(
            "../../../tests/fixtures/store-v12/items/01M8RQKSEG0000000000000002.md"
        ))
        .unwrap();
        match self {
            Self::Stage => item.todo.as_mut().unwrap().stages[0].note = text,
            Self::Resource => item.resources[0].note = text,
            Self::Body => item.body = text.unwrap_or_default(),
            Self::Description => unreachable!(),
        }
        item.to_bytes()
    }

    fn kind(self) -> DocKind {
        if let Self::Description = self {
            DocKind::Workflow
        } else {
            DocKind::Item
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Stage => "todo.stages[s20001].note",
            Self::Resource => "resources[ref001].note",
            Self::Description => "stages[first].description",
            Self::Body => "body",
        }
    }

    // None for the expected text denotes a conflict, not a clean removal.
    fn check(
        self,
        base: Option<&str>,
        left: Option<&str>,
        right: Option<&str>,
        clean: Option<&str>,
    ) {
        let base = self.doc(base);
        for (l, r) in [(left, right), (right, left)] {
            let local = [b"\xef\xbb\xbf".as_slice(), &self.doc(l)].concat();
            let result = merge3(self.kind(), Some(&base), &local, &self.doc(r));
            let expected = clean.or(r);
            assert_eq!(
                result.conflicts,
                if clean.is_some() {
                    vec![]
                } else {
                    vec![conflict(self.key(), l, r)]
                },
                "{}",
                self.key()
            );
            assert_eq!(result.bytes, self.doc(expected), "{}", self.key());
        }
    }
}

#[test]
fn adjacent_note_line_edits_combine_in_either_order_but_the_body_keeps_diffy() {
    let (b, l, r) = (Some("a\nb\nc"), Some("A\nb\nc"), Some("a\nB\nc"));
    for field in NOTE_FIELDS {
        field.check(b, l, r, Some("A\nB\nc"));
    }
    TextField::Body.check(b, l, r, None);
}

#[test]
fn surrounding_lines_identify_repeated_note_lines() {
    for field in NOTE_FIELDS {
        field.check(
            Some("intro\nalpha\nbeta\n\nend"),
            Some("intro\n\nbeta\n\nend"),
            Some("intro\nalpha\nBETA\n\nend"),
            Some("intro\n\nBETA\n\nend"),
        );
        field.check(
            Some("intro\nalpha\nbeta\n\nend"),
            Some("intro\n\n\nbeta\n\nend"),
            Some("intro\nalpha\nBETA\n\nend"),
            Some("intro\n\n\nBETA\n\nend"),
        );
        field.check(
            Some("intro\n\nbeta\n\nend"),
            Some("intro\nbeta\n\nend"),
            Some("intro\n\nBETA\n\nend"),
            Some("intro\nBETA\n\nend"),
        );
        // Neither sequence of shared lines embeds in the other; a,b,x is the
        // only longest pairing before end. Matching the first x would lose a,b.
        field.check(
            Some("x\na\nb\nx\nend"),
            Some("a\nb\nx\na\nend"),
            Some("x\nA\nb\nx\nend"),
            Some("A\nb\nx\na\nend"),
        );
    }
}

#[test]
fn ambiguous_line_reordering_keeps_the_diffy_result() {
    let (base, moved, edited) = ("a\nb\nc\nend", "b\na\nc\nend", "a\nB\nc\nend");
    for (l, r) in [(moved, edited), (edited, moved)] {
        let expected = diffy::merge(base, l, r);
        for field in NOTE_FIELDS {
            let result = merge3(
                field.kind(),
                Some(&field.doc(Some(base))),
                &field.doc(Some(l)),
                &field.doc(Some(r)),
            );
            let conflicts = if expected.is_ok() {
                vec![]
            } else {
                vec![conflict(field.key(), Some(l), Some(r))]
            };
            assert_eq!(result.conflicts, conflicts);
            assert_eq!(
                result.bytes,
                field.doc(Some(expected.as_deref().unwrap_or(r)))
            );
        }
    }
}

// Enumerate sequences of index pairs, not paths that can skip the same lines in
// several orders. Used only for short test inputs; independent of the diff library.
fn only_longest_pairing(base: &[&str], side: &[&str]) -> Option<Vec<(usize, usize)>> {
    let mut all = vec![Vec::<(usize, usize)>::new()];
    for (i, line) in base.iter().enumerate() {
        let previous = all.len();
        for j in (0..side.len()).filter(|&j| side[j] == *line) {
            for k in 0..previous {
                if all[k].last().is_none_or(|&(_, last)| last < j) {
                    let mut pairs = all[k].clone();
                    pairs.push((i, j));
                    all.push(pairs);
                }
            }
        }
    }
    let longest = all.iter().map(Vec::len).max()?;
    let mut best = all.into_iter().filter(|p| p.len() == longest);
    let first = best.next()?;
    best.next().is_none().then_some(first)
}

#[test]
fn a_replacement_of_a_uniquely_paired_survivor_lands_on_that_physical_line() {
    let mut variants = vec![vec![]];
    for len in 1..=4 {
        let mut next = Vec::new();
        for prefix in variants.iter().filter(|p| p.len() == len - 1) {
            for word in ["", "word", "x"] {
                let mut lines = prefix.clone();
                lines.push(word);
                next.push(lines);
            }
        }
        variants.extend(next);
    }
    let text = |lines: &[&str]| format!("intro\n{}\nend", lines.join("\n"));
    let mut checked = 0;
    for base in [["word", "x", "", "word"], ["", "word", "", "x"]] {
        for side in variants.iter().filter(|s| !s.is_empty() && **s != base) {
            let Some(pairs) = only_longest_pairing(&base, side) else {
                continue;
            };
            for &(i, j) in &pairs {
                // Exclude insertions at either boundary of the remote replacement.
                let inserted_before =
                    j > 0 && (i == 0 || pairs.iter().any(|&(b, s)| b + 1 == i && s + 1 < j));
                let inserted_after = j + 1 < side.len()
                    && (i + 1 == base.len() || pairs.iter().any(|&(b, s)| b == i + 1 && s > j + 1));
                if inserted_before || inserted_after {
                    continue;
                }
                let mut remote = base;
                remote[i] = "changed";
                if only_longest_pairing(&base, &remote).is_none() {
                    continue;
                }
                let mut expected = side.clone();
                expected[j] = "changed";
                TextField::Description.check(
                    Some(&text(&base)),
                    Some(&text(side)),
                    Some(&text(&remote)),
                    Some(&text(&expected)),
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 100);
}

#[test]
fn interleaved_note_edits_retain_line_endings_indentation_and_spaces() {
    for field in NOTE_FIELDS {
        field.check(
            Some("\tα  \r\n b\n\nc\r\nd  "),
            Some("\tΑ  \r\n b\n\n C\r\nd  "),
            Some("\tα  \r\n B \n\nc\r\n\tD  "),
            Some("\tΑ  \r\n B \n\n C\r\n\tD  "),
        );
        field.check(
            Some("a\nb\nc"),
            Some("A\nb\nc"),
            Some("overlap\nb\nC"),
            None,
        );
        field.check(None, Some("new\nlocal"), Some("new\nremote"), None);
        field.check(Some("a\nb"), None, Some("A\nb"), None);
        field.check(
            Some("a\nb\nc"),
            Some("a\r\nb\nc"),
            Some("a\n\tb  \nc"),
            Some("a\r\n\tb  \nc"),
        );
        let base = field.doc(None);
        let local = [
            b"\xef\xbb\xbf".as_slice(),
            &field.doc(Some("  one\r\nlast\n")),
        ]
        .concat();
        for (l, r) in [(&local, &base), (&base, &local), (&local, &local)] {
            let result = merge3(field.kind(), Some(&base), l, r);
            assert!(result.conflicts.is_empty());
            assert_eq!(result.bytes, local);
        }
    }
    TextField::Description.check(
        Some("first\nlast\r\n"),
        Some("FIRST\nlast\r\n"),
        Some("first\nlast\n"),
        Some("FIRST\nlast\n"),
    );
}

#[test]
fn note_insertions_deletions_and_repeated_lines_preserve_both_edits_or_conflict() {
    for field in NOTE_FIELDS {
        field.check(
            Some("a\nb\nc\nd\nend"),
            Some("a\nextra\nb\nc\nd\nend"),
            Some("a\nb\nc\nend"),
            Some("a\nextra\nb\nc\nend"),
        );
        field.check(
            Some("a\nb\nend"),
            Some("a\nleft\nb\nend"),
            Some("a\nright\nb\nend"),
            None,
        );
        field.check(Some("a\nb\nend"), Some("a\nend"), Some("a\nB\nend"), None);
        // Losing an occurrence makes the pairing of the repeated line ambiguous.
        // A separated edit still merges through diffy; an edit in the same region parks.
        field.check(
            Some("same\nsame\nmiddle\nlast"),
            Some("first\nsame\nmiddle\nlast"),
            Some("same\nsame\nmiddle\nremote"),
            Some("first\nsame\nmiddle\nremote"),
        );
        field.check(
            Some("same\nsame\nend"),
            Some("first\nsame\nend"),
            Some("same\nsecond\nend"),
            None,
        );
    }
}

#[test]
fn wholesale_replacements_of_notes_keep_the_whole_remote_text() {
    let bulk = |prefix| {
        (0..10_000)
            .map(|n| format!("{prefix} {n:06}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let (b, l, r) = (bulk('b'), bulk('l'), bulk('r'));
    for field in NOTE_FIELDS {
        field.check(Some(&b), Some(&l), Some(&r), None);
        let base = format!("repeat\nrepeat\nheader\n{b}\nfooter\nrepeat\nend");
        let local = format!("repeat\nrepeat\nupdated header\n{l}\nextra\nfooter\nrepeat\nend");
        let remote = format!("repeat\nrepeat\nheader\n{r}\nupdated footer\nrepeat\nend");
        field.check(Some(&base), Some(&local), Some(&remote), None);
        // Two wholesale replacements of *different*, directly adjacent blocks.
        let (b1, b2) = b.split_at(b.find("b 005000").unwrap());
        let local = format!("{l}\n{b2}");
        let remote = format!("{b1}{r}");
        let both = format!("{l}\n{r}");
        field.check(Some(&b), Some(&local), Some(&remote), Some(&both));
    }
}
