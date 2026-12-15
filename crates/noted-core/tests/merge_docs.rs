use noted_core::{Conflict, DocKind, Merged, item::Item, limits::MAX_DOC_BYTES, merge3};
use serde_json::Value;
use toml::Table;

const ITEM: &[u8] =
    include_bytes!("../../../tests/fixtures/store-basic/items/01M8S1XAQ5Y1WSVDHG0MDZ67K9.md");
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
        (DocKind::Workflow, &b"name='a'\n"[..], b"name='b'".to_vec()),
        (DocKind::Config, &b"x=1\n"[..], b"x=2".to_vec()),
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
    type Row<'a> = (
        &'a str,
        Option<&'a str>,
        &'a str,
        &'a str,
        &'a str,
        &'a [(&'a str, Option<&'a str>, Option<&'a str>)],
    );
    let cases: &[Row] = &[
        (
            "independent scalar keys",
            Some("a=1\nb=2"),
            "a=2\nb=2",
            "a=1\nb=3",
            "a=2\nb=3",
            &[],
        ),
        (
            "concurrent edits",
            Some("a=1"),
            "a=2",
            "a=3",
            "a=3",
            &[("a", Some("2"), Some("3"))],
        ),
        (
            "removed against unchanged",
            Some("a=1"),
            "",
            "a=1\nb=2",
            "b=2",
            &[],
        ),
        (
            "edited against removed",
            Some("a=1"),
            "a=2",
            "",
            "",
            &[("a", Some("2"), None)],
        ),
        (
            "removed against edited",
            Some("a=1"),
            "",
            "a=2",
            "a=2",
            &[("a", None, Some("2"))],
        ),
        (
            "concurrent additions without base",
            None,
            "name='l'\nx=true",
            "name='r'\ny=2026-12-01",
            "name='r'\nx=true\ny=2026-12-01",
            &[("name", Some("l"), Some("r"))],
        ),
        (
            "whole config table",
            Some("[archive]\na=1\nb=1"),
            "[archive]\na=2\nb=1",
            "[archive]\na=1\nb=2",
            "[archive]\na=1\nb=2",
            &[(
                "archive",
                Some("{ a = 2, b = 1 }"),
                Some("{ a = 1, b = 2 }"),
            )],
        ),
        (
            "workflow stages are one value",
            Some("[[stages]]\nname='a'"),
            "[[stages]]\nname='l'",
            "[[stages]]\nname='r'",
            "[[stages]]\nname='r'",
            &[(
                "stages",
                Some("[{ name = \"l\" }]"),
                Some("[{ name = \"r\" }]"),
            )],
        ),
        (
            "BOM CRLF and equivalent number spelling",
            Some("x=16"),
            "\u{feff}x=0x10\r\ny = 1",
            "x=17",
            "x=17\ny=1",
            &[],
        ),
    ];
    for kind in [DocKind::Config, DocKind::Workflow] {
        for &(name, b, l, r, expected, texts) in cases {
            let merged = merge3(kind, b.map(str::as_bytes), l.as_bytes(), r.as_bytes());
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
}

#[test]
fn semantic_nan_equality_in_nested_toml() {
    let b = b"x={nested=[nan]}";
    let l = b"x = { nested=[nan] }\nlocal = true";
    let r = b"remote = true";
    let merged = merge3(DocKind::Config, Some(b), l, r);
    assert!(merged.conflicts.is_empty());
    assert_eq!(
        toml::from_slice::<Table>(&merged.bytes).unwrap(),
        toml::from_str::<Table>("local=true\nremote=true").unwrap()
    );
}

#[test]
fn extension_table_cannot_turn_into_a_datetime_during_toml_merge() {
    for l in [
        "[extension]\n'$__toml_private_datetime'='2026-01-01'",
        r#"extension=[{"\u0024__toml_private_datetime"='2026-01-01'}]"#,
    ] {
        whole_conflict(DocKind::Config, None, l.as_bytes(), b"name='r'");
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
