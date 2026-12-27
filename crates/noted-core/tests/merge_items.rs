//! Named §7.3 cases. Each row specifies edits to the same base, the entire
//! expected document and both texts of every expected conflict.

use noted_core::{Conflict, DocKind, Item, Kind, Stage, StageStatus, Todo, TodoState, merge3};

const BASE: &str = "+++\n\
id = '00000000000000000000000001'\nkind = 'todo'\ntitle = 'base'\nposition = 'U'\n\
tags = ['keep', 'old']\ncreated = '2026-01-01T00:00:00Z'\nupdated = '2026-01-02T00:00:00Z'\n\
weight = 10\n[todo]\nstate = 'open'\nworkflow = 'simple'\ndue = 2026-12-25\ncost = 1\n\
[[todo.stages]]\nid = 'stage1'\nname = 'first'\nstatus = 'not_started'\nowner = 'base'\n\
[[todo.stages]]\nid = 'stage2'\nname = 'last'\nstatus = 'skipped'\n\
[[resources]]\nid = 'res001'\nurl = 'https://example.org/a'\ntitle = 'link'\nsize = 8\n\
[[resources]]\nid = 'res002'\nurl = 'https://example.org/b'\n+++\n\nfirst\r\n\r\nmiddle\r\n\r\nlast\0";

type Texts<'a> = (&'a str, Option<&'a str>, Option<&'a str>);
type Edits<'a> = &'a [(&'a str, &'a str)];

fn edit(edits: Edits<'_>) -> String {
    let mut text = BASE.to_owned();
    for &(from, to) in edits {
        assert_eq!(
            text.matches(from).count(),
            1,
            "ambiguous test edit {from:?}"
        );
        text = text.replace(from, to);
    }
    text
}

fn assert_item(
    name: &str,
    base: Option<&[u8]>,
    local: &[u8],
    remote: &[u8],
    mut expected: Item,
    texts: &[Texts<'_>],
) {
    let result = merge3(DocKind::Item, base, local, remote);
    assert_eq!(
        result,
        merge3(DocKind::Item, base, local, remote),
        "{name}: repeat"
    );
    expected.normalize();
    let parsed = Item::parse(&result.bytes).unwrap();
    assert!(parsed.validate().is_empty(), "{name}: invalid merged item");
    assert_eq!(parsed, expected, "{name}");
    assert_eq!(result.bytes, expected.to_bytes(), "{name}: canonical bytes");
    let expected_conflicts: Vec<_> = texts
        .iter()
        .map(|&(key, l, r)| Conflict {
            key: key.into(),
            local: l.map(str::to_owned),
            remote: r.map(str::to_owned),
        })
        .collect();
    assert_eq!(result.conflicts, expected_conflicts, "{name}");
}

#[test]
fn structural_merge_keeps_the_stored_todo_rank() {
    let base = edit(&[("[todo]", "[todo]\nrank = 'U'")]);
    let local = base.replace("rank = 'U'", "rank = 'V'");
    let remote = base.replace("title = 'base'", "title = 'remote'");
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
    );
    assert!(merged.conflicts.is_empty());
    let expected = remote.replace("rank = 'U'", "rank = 'V'");
    assert_eq!(
        merged.bytes,
        Item::parse(expected.as_bytes()).unwrap().to_bytes()
    );
    assert!(
        std::str::from_utf8(&merged.bytes)
            .unwrap()
            .contains("\nrank = \"V\"\n")
    );
}

#[test]
fn stage_rename_and_note_edit_keep_the_existing_need() {
    let base = edit(&[("owner = 'base'", "needs = ['stage2']\nowner = 'base'")]);
    let local = base.replace("name = 'first'", "name = 'renamed'");
    let remote = base.replace("owner = 'base'", "note = 'phone edit'\nowner = 'base'");
    let expected = remote.replace("name = 'first'", "name = 'renamed'");
    assert_item(
        "F-2",
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
        Item::parse(expected.as_bytes()).unwrap(),
        &[],
    );
}

fn repeated_need_local() -> String {
    edit(&[(
        "owner = 'base'",
        "needs = ['stage2', 'stage2'] # laptop\nowner = 'base'",
    )])
}

#[test]
fn raw_shortcut_keeps_the_repeated_need_and_its_diagnostic() {
    let local = repeated_need_local();
    let result = merge3(
        DocKind::Item,
        Some(BASE.as_bytes()),
        local.as_bytes(),
        BASE.as_bytes(),
    );
    assert_eq!(result.bytes, local.as_bytes());
    assert!(result.conflicts.is_empty());
    let parsed = Item::parse(&result.bytes).unwrap();
    assert_eq!(
        noted_core::graph::diagnose(parsed.todo.as_ref().unwrap()),
        [noted_core::graph::Diagnostic::RepeatedNeed {
            stage: "stage1".into(),
            need: "stage2".into()
        }]
    );
}

#[test]
fn structural_merge_writes_one_need_for_a_whole_or_field_merged_stage() {
    let local = repeated_need_local();
    let title = BASE.replace("title = 'base'", "title = 'phone'");
    for remote in [
        title.clone(),
        title.replace("name = 'first'", "name = 'renamed'"),
    ] {
        let expected = remote.replace("owner = 'base'", "needs = ['stage2']\nowner = 'base'");
        assert_item(
            "canonical need",
            Some(BASE.as_bytes()),
            local.as_bytes(),
            remote.as_bytes(),
            Item::parse(expected.as_bytes()).unwrap(),
            &[],
        );
    }
}

#[test]
fn needs_merge_as_sets_even_if_the_union_closes_a_cycle() {
    let base = edit(&[(
        "owner = 'base'",
        "needs = ['remove', 'keepit']\nowner = 'base'",
    )]);
    let local = base.replace("'remove', 'keepit'", "'stage2', 'local1', 'keepit'");
    let remote = base
        .replace("'remove', 'keepit'", "'remove', 'keepit', 'other1'")
        .replace("name = 'last'", "name = 'last'\nneeds = ['stage1']");
    let expected = remote.replace(
        "'remove', 'keepit', 'other1'",
        "'keepit', 'local1', 'other1', 'stage2'",
    );
    for (l, r) in [(&local, &remote), (&remote, &local)] {
        assert_item(
            "cycle, dangling needs and skipped waiter",
            Some(base.as_bytes()),
            l.as_bytes(),
            r.as_bytes(),
            Item::parse(expected.as_bytes()).unwrap(),
            &[],
        );
    }
}

#[test]
fn merged_item_keeps_self_and_over_limit_needs() {
    let base = Item::parse(BASE.as_bytes()).unwrap();
    let mut local = base.clone();
    stages(&mut local)[0].needs = (0..noted_core::limits::MAX_STAGE_NEEDS)
        .map(|i| format!("n{i:05}"))
        .collect();
    let mut remote = base.clone();
    stages(&mut remote)[0].needs.push("stage1".into());
    let mut expected = local.clone();
    stages(&mut expected)[0].needs.push("stage1".into());
    assert_item(
        "over-limit and self need",
        Some(&base.to_bytes()),
        &local.to_bytes(),
        &remote.to_bytes(),
        expected,
        &[],
    );
}

#[test]
fn deleting_a_prerequisite_keeps_new_needs_and_keeps_an_edited_stage() {
    let base = Item::parse(BASE.as_bytes()).unwrap();
    let mut remote = base.clone();
    drop_first(&mut remote);
    remote.normalize();
    let mut local = base.clone();
    stages(&mut local)[1].needs.push("stage1".into());
    let mut dangling = remote.clone();
    stages(&mut dangling)[0].needs.push("stage1".into());
    assert_item(
        "delete unchanged prerequisite",
        Some(&base.to_bytes()),
        &local.to_bytes(),
        &remote.to_bytes(),
        dangling,
        &[],
    );
    // Only A's needs changed: same_stage must count them when comparing with deletion.
    stages(&mut local)[0].needs.push("stage2".into());
    let mut expected = local.clone();
    rotate(&mut expected); // remote order then the retained, unpositioned A
    assert_item(
        "retain edited prerequisite",
        Some(&base.to_bytes()),
        &local.to_bytes(),
        &remote.to_bytes(),
        expected,
        &[],
    );
}

#[test]
fn a_cycle_can_appear_when_a_new_stage_resolves_a_dangling_need() {
    let local = Item::parse(BASE.as_bytes()).unwrap();
    let mut base = local.clone();
    stages(&mut base).truncate(1);
    let mut remote = base.clone();
    stages(&mut remote)[0].needs = vec!["stage2".into()];
    let mut local = local;
    stages(&mut local)[1].needs = vec!["stage1".into()];
    let mut expected = local.clone();
    stages(&mut expected)[0].needs = vec!["stage2".into()];
    assert_item(
        "new stage closes cycle",
        Some(&base.to_bytes()),
        &local.to_bytes(),
        &remote.to_bytes(),
        expected,
        &[],
    );
}

#[test]
fn removing_todo_against_only_rank_or_needs_is_a_table_conflict() {
    let base = Item::parse(BASE.as_bytes()).unwrap();
    let mut note = base.clone();
    convert(&mut note);
    let mut ranked = base.clone();
    todo(&mut ranked).rank = Some("A".parse().unwrap());
    let mut dependent = base.clone();
    stages(&mut dependent)[0].needs = vec!["stage2".into()];
    for edited in [ranked, dependent] {
        for (l, r) in [(&note, &edited), (&edited, &note)] {
            let merged = merge3(
                DocKind::Item,
                Some(&base.to_bytes()),
                &l.to_bytes(),
                &r.to_bytes(),
            );
            assert_eq!(merged.bytes, r.to_bytes());
            assert_eq!(
                merged
                    .conflicts
                    .iter()
                    .map(|c| c.key.as_str())
                    .collect::<Vec<_>>(),
                ["todo"]
            );
        }
    }
}

#[test]
fn stage_and_resource_markdown_merge_lines_and_report_the_exact_losing_text() {
    for (anchor, key) in [
        ("owner = 'base'", "todo.stages[stage1].note"),
        ("size = 8", "resources[res001].note"),
    ] {
        let base = BASE.replace(anchor, &format!("{anchor}\nnote = '''one\nmiddle\nlast'''"));
        let local = base.replace("'''one", "'''laptop");
        let remote = base.replace("last'''", "phone'''");
        let expected = remote.replace("'''one", "'''laptop");
        assert_item(
            key,
            Some(base.as_bytes()),
            local.as_bytes(),
            remote.as_bytes(),
            Item::parse(expected.as_bytes()).unwrap(),
            &[],
        );
        let remote = base.replace("'''one", "'''phone");
        assert_item(
            key,
            Some(base.as_bytes()),
            local.as_bytes(),
            remote.as_bytes(),
            Item::parse(remote.as_bytes()).unwrap(),
            &[(
                key,
                Some("laptop\nmiddle\nlast"),
                Some("phone\nmiddle\nlast"),
            )],
        );
        assert_item(
            key,
            Some(base.as_bytes()),
            local.as_bytes(),
            BASE.as_bytes(),
            Item::parse(BASE.as_bytes()).unwrap(),
            &[(key, Some("laptop\nmiddle\nlast"), None)],
        );
        // The local file selected for parking retains its hand-written TOML (and body NUL).
        assert_eq!(
            local.as_bytes(),
            BASE.replace(
                anchor,
                &format!("{anchor}\nnote = '''laptop\nmiddle\nlast'''")
            )
            .as_bytes()
        );
    }
}

fn stage_note_at(note: &str, updated: Option<&str>) -> Item {
    let mut item = Item::parse(BASE.as_bytes()).unwrap();
    let stage = &mut stages(&mut item)[0];
    stage.note = Some(note.into());
    stage.updated = updated.map(|stamp| stamp.parse().unwrap());
    item
}

#[test]
fn stage_note_saves_at_different_instants_merge_the_text_and_the_later_stamp() {
    let first = Some("2026-01-03T00:00:00Z");
    let last = Some("2026-01-03T00:00:01Z");
    for original in [None, Some("2026-01-01T00:00:00Z")] {
        let base = stage_note_at("one\ntwo", original).to_bytes();
        for (local_at, remote_at) in [(first, last), (last, first)] {
            let local = stage_note_at("laptop\ntwo", local_at).to_bytes();
            assert_item(
                "separate lines saved one second apart",
                Some(&base),
                &local,
                &stage_note_at("one\nphone", remote_at).to_bytes(),
                stage_note_at("laptop\nphone", last),
                &[],
            );
            assert_item(
                "same line saved one second apart",
                Some(&base),
                &local,
                &stage_note_at("phone\ntwo", remote_at).to_bytes(),
                stage_note_at("phone\ntwo", last),
                &[(
                    "todo.stages[stage1].note",
                    Some("laptop\ntwo"),
                    Some("phone\ntwo"),
                )],
            );
        }
    }
}

#[test]
fn editing_or_clearing_one_stage_stamp_keeps_the_optional_field_rules() {
    let original = Some("2026-01-03T00:00:00Z");
    let earlier = Some("2026-01-02T00:00:00Z");
    let base = stage_note_at("base", original).to_bytes();
    for corrected in [earlier, None] {
        let local = stage_note_at("base", corrected).to_bytes();
        let remote = stage_note_at("phone", original).to_bytes();
        for (l, r) in [(&local, &remote), (&remote, &local)] {
            assert_item(
                "one timestamp edit",
                Some(&base),
                l,
                r,
                stage_note_at("phone", corrected),
                &[],
            );
        }
    }
    assert_item(
        "removing a stamp against a changed stamp",
        Some(&base),
        &stage_note_at("base", None).to_bytes(),
        &stage_note_at("phone", earlier).to_bytes(),
        stage_note_at("phone", earlier),
        &[("todo.stages[stage1].updated", None, earlier)],
    );
}

#[test]
fn card_moves_and_ticks_merge_with_exact_rank_conflicts() {
    let base = edit(&[
        ("[todo]", "[todo]\nrank = 'A'"),
        ("'keep', 'old'", "'also', 'todo'"),
    ]);
    let local = base
        .replace("'todo']", "'doing']")
        .replace("rank = 'A'", "rank = 'C' # laptop");
    let tick = |text: &str| {
        text.replace("'not_started'", "'done'")
            .replace("state = 'open'", "state = 'done'")
    };
    let remote = tick(&base);
    let expected = tick(&local);
    for side in [&base, &local, &remote] {
        assert!(Item::parse(side.as_bytes()).unwrap().validate().is_empty());
    }
    for (l, r) in [(&local, &remote), (&remote, &local)] {
        assert_item(
            "move versus tick",
            Some(base.as_bytes()),
            l.as_bytes(),
            r.as_bytes(),
            Item::parse(expected.as_bytes()).unwrap(),
            &[],
        );
    }
    let remote = base
        .replace("'todo']", "'doing']")
        .replace("rank = 'A'", "rank = 'C'");
    assert_item(
        "same move",
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
        Item::parse(remote.as_bytes()).unwrap(),
        &[],
    );
    let remote = remote
        .replace("'doing']", "'blocked']")
        .replace("rank = 'C'", "rank = 'F'");
    let expected = remote.replace("'blocked']", "'blocked', 'doing']");
    assert_item(
        "divergent moves",
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
        Item::parse(expected.as_bytes()).unwrap(),
        &[("todo.rank", Some("C"), Some("F"))],
    );
    let losing_move = edit(&[
        ("'keep', 'old'", "'also', 'doing'"),
        ("[todo]", "[todo]\nrank = 'C' # laptop"),
    ]);
    assert_eq!(local.as_bytes(), losing_move.as_bytes());
    let unranked = base
        .replace("rank = 'A'\n", "")
        .replace("title = 'base'", "title = 'phone'");
    assert_item(
        "rank edited against removed",
        Some(base.as_bytes()),
        local.as_bytes(),
        unranked.as_bytes(),
        Item::parse(unranked.replace("'todo']", "'doing']").as_bytes()).unwrap(),
        &[("todo.rank", Some("C"), None)],
    );
    let rename = base.replace("'base'\nposition", "'renamed'\nposition");
    assert_item(
        "rank removed",
        Some(base.as_bytes()),
        unranked.as_bytes(),
        base.replace("weight = 10", "weight = 11").as_bytes(),
        Item::parse(unranked.replace("weight = 10", "weight = 11").as_bytes()).unwrap(),
        &[],
    );
    let added = local.replace("'doing']", "'todo']");
    assert_item(
        "rank added",
        Some(base.replace("rank = 'A'\n", "").as_bytes()),
        added.as_bytes(),
        rename.replace("rank = 'A'\n", "").as_bytes(),
        Item::parse(
            added
                .replace("'base'\nposition", "'renamed'\nposition")
                .as_bytes(),
        )
        .unwrap(),
        &[],
    );
}

#[test]
fn named_item_field_cases() {
    const L: Edits = &[("title = 'base'", "title = 'local'")];
    const R: Edits = &[("title = 'base'", "title = 'remote'")];
    const LC: Edits = &[("state = 'open'", "state = 'cancelled'")];
    const TICK: Edits = &[("'not_started'", "'done'")];
    const RENAME: Edits = &[("name = 'last'", "name = 'renamed'")];
    const BLOCK: Edits = &[("'not_started'", "'blocked'")];
    const TITLE: &[Texts] = &[("title", Some("local"), Some("remote"))];
    const STATUS: &[Texts] = &[("todo.stages[stage1].status", Some("done"), Some("blocked"))];
    const PLUS: Edits = &[("'keep', 'old'", "'keep', 'old', 'new'")];
    const MINUS: Edits = &[("'keep', 'old'", "'keep'")];
    const DROP_DUE: Edits = &[("due = 2026-12-25\n", "")];
    const NEW_DUE: Edits = &[("2026-12-25", "2027-01-01")];
    const EARLY: Edits = &[("2026-01-02T00:00:00Z", "2026-01-03T00:00:00Z")];
    const LATE: Edits = &[("2026-01-02T00:00:00Z", "2026-01-04T00:00:00.5Z")];
    const FIRST: Edits = &[("first\r\n", "start\r\n")];
    const LAST: Edits = &[("last\0", "end\0")];
    const LOCAL_PARENT: Edits = &[(
        "position =",
        "parent = '00000000000000000000000002'\nposition =",
    )];
    const REMOTE_PARENT: Edits = &[(
        "position =",
        "parent = '00000000000000000000000003'\nposition =",
    )];
    type Row<'a> = (&'a str, Edits<'a>, Edits<'a>, Edits<'a>, &'a [Texts<'a>]);
    let cases: &[Row] = &[
        ("title changed locally", L, &[], L, &[]),
        ("title changed remotely", &[], R, R, &[]),
        ("title changed identically", L, L, L, &[]),
        ("divergent titles", L, R, R, TITLE),
        (
            "item moved on both sides",
            LOCAL_PARENT,
            REMOTE_PARENT,
            REMOTE_PARENT,
            &[(
                "parent",
                Some("00000000000000000000000002"),
                Some("00000000000000000000000003"),
            )],
        ),
        (
            "move and reorder",
            LOCAL_PARENT,
            &[("'U'", "'F'")],
            &[LOCAL_PARENT[0], ("'U'", "'F'")],
            &[],
        ),
        (
            "reordered twice",
            &[("'U'", "'F'")],
            &[("'U'", "'k'")],
            &[("'U'", "'k'")],
            &[("position", Some("F"), Some("k"))],
        ),
        ("tag added on both sides", PLUS, PLUS, PLUS, &[]),
        (
            "different tag additions",
            PLUS,
            &[("'old']", "'old', 'other']")],
            &[("'old']", "'old', 'new', 'other']")],
            &[],
        ),
        ("both remove the same tag", MINUS, MINUS, MINUS, &[]),
        (
            "add tag locally and remove remotely",
            PLUS,
            MINUS,
            &[("'old']", "'new']")],
            &[],
        ),
        (
            "both remove a different tag",
            MINUS,
            &[("'keep', 'old'", "'old'")],
            &[("'keep', 'old'", "")],
            &[],
        ),
        (
            "unordered repeating tags are sets",
            &[("'keep', 'old'", "'old', 'keep', 'old'")],
            MINUS,
            MINUS,
            &[],
        ),
        ("later local updated", LATE, EARLY, LATE, &[]),
        ("later remote updated", EARLY, LATE, LATE, &[]),
        (
            "new workflow and no due date",
            &[("'simple'", "'revised'")],
            DROP_DUE,
            &[("'simple'", "'revised'"), DROP_DUE[0]],
            &[],
        ),
        (
            "workflow edited versus removed",
            &[("'simple'", "'revised'")],
            &[("workflow = 'simple'\n", "")],
            &[("workflow = 'simple'\n", "")],
            &[("todo.workflow", Some("revised"), None)],
        ),
        (
            "due removed versus edited",
            DROP_DUE,
            NEW_DUE,
            NEW_DUE,
            &[("todo.due", None, Some("2027-01-01"))],
        ),
        (
            "stage ticked locally, another stage renamed remotely",
            TICK,
            RENAME,
            &[TICK[0], RENAME[0]],
            &[],
        ),
        (
            "same stage set to different statuses",
            TICK,
            BLOCK,
            BLOCK,
            STATUS,
        ),
        (
            "same stage renamed and ticked",
            &[("name = 'first'", "name = 'renamed'")],
            TICK,
            &[("name = 'first'", "name = 'renamed'"), TICK[0]],
            &[],
        ),
        (
            "cancel locally while remote finishes",
            LC,
            TICK,
            &[LC[0], TICK[0]],
            &[],
        ),
        (
            "cancel remotely while local finishes",
            TICK,
            LC,
            &[LC[0], TICK[0]],
            &[],
        ),
        (
            "stale done is derived again",
            &[("state = 'open'", "state = 'done'")],
            BLOCK,
            BLOCK,
            &[],
        ),
        ("stale open becomes done", TICK, R, &[TICK[0], R[0]], &[]),
        (
            "resource note and URL edits",
            &[("title = 'link'", "title = 'link'\nnote = 'info'")],
            &[("example.org/a", "example.org/c")],
            &[
                ("title = 'link'", "title = 'link'\nnote = 'info'"),
                ("example.org/a", "example.org/c"),
            ],
            &[],
        ),
        (
            "resource title removed versus edited",
            &[("title = 'link'\n", "")],
            &[("title = 'link'", "title = 'new'")],
            &[("title = 'link'", "title = 'new'")],
            &[("resources[res001].title", None, Some("new"))],
        ),
        (
            "top-level integer collision",
            &[("weight = 10", "weight = 9")],
            &[("weight = 10", "weight = 11")],
            &[("weight = 10", "weight = 11")],
            &[("weight", Some("9"), Some("11"))],
        ),
        (
            "todo extension date collision",
            &[("cost = 1", "cost = 2026-11-01")],
            &[("cost = 1", "cost = 2026-11-02")],
            &[("cost = 1", "cost = 2026-11-02")],
            &[("todo.cost", Some("2026-11-01"), Some("2026-11-02"))],
        ),
        (
            "stage extension collision",
            &[("owner = 'base'", "owner = 'l'")],
            &[("owner = 'base'", "owner = 'r'")],
            &[("owner = 'base'", "owner = 'r'")],
            &[("todo.stages[stage1].owner", Some("l"), Some("r"))],
        ),
        (
            "resource extension removed versus edited",
            &[("size = 8\n", "")],
            &[("size = 8", "size = 9")],
            &[("size = 8", "size = 9")],
            &[("resources[res001].size", None, Some("9"))],
        ),
        (
            "extra tables are atomic",
            &[("weight = 10", "weight = {opt = true}")],
            &[("weight = 10", "weight = {opt = false}")],
            &[("weight = 10", "weight = {opt = false}")],
            &[("weight", Some("{ opt = true }"), Some("{ opt = false }"))],
        ),
        (
            "unusual nested extension survives",
            &[(
                "cost = 1",
                "cost = [{'$__toml_private_datetime' = '2001-01-01'}, 1]",
            )],
            R,
            &[
                (
                    "cost = 1",
                    "cost = [{'$__toml_private_datetime' = '2001-01-01'}, 1]",
                ),
                R[0],
            ],
            &[],
        ),
        ("body only local", FIRST, R, &[FIRST[0], R[0]], &[]),
        ("body only remote", L, LAST, &[L[0], LAST[0]], &[]),
        ("same body change on both sides", FIRST, FIRST, FIRST, &[]),
        (
            "body edited in different paragraphs",
            FIRST,
            LAST,
            &[FIRST[0], LAST[0]],
            &[],
        ),
        (
            "body edited in the same line",
            LAST,
            &[("last\0", "finish\0")],
            &[("last\0", "finish\0")],
            &[(
                "body",
                Some("first\r\n\r\nmiddle\r\n\r\nend\0"),
                Some("first\r\n\r\nmiddle\r\n\r\nfinish\0"),
            )],
        ),
        (
            "empty body is text not absent",
            &[("first\r\n\r\nmiddle\r\n\r\nlast\0", "")],
            LAST,
            LAST,
            &[("body", Some(""), Some("first\r\n\r\nmiddle\r\n\r\nend\0"))],
        ),
        (
            "two conflicts do not swallow clean edits",
            &[TICK[0], L[0], PLUS[0]],
            &[BLOCK[0], R[0], FIRST[0]],
            &[BLOCK[0], R[0], FIRST[0], PLUS[0]],
            &[STATUS[0], TITLE[0]],
        ),
    ];
    for &(name, l, r, expected, conflicts) in cases {
        // Different comments force structural merging even for semantically equal sides.
        let local = edit(l).replacen("+++\n", "+++\n# local\n", 1);
        let remote = edit(r).replacen("+++\n", "+++\n# remote\n", 1);
        assert_item(
            name,
            Some(BASE.as_bytes()),
            local.as_bytes(),
            remote.as_bytes(),
            Item::parse(edit(expected).as_bytes()).unwrap(),
            conflicts,
        );
    }
}

fn todo(i: &mut Item) -> &mut Todo {
    i.todo.as_mut().unwrap()
}
fn stages(i: &mut Item) -> &mut Vec<Stage> {
    &mut todo(i).stages
}
fn drop_first(i: &mut Item) {
    stages(i).remove(0);
}
fn tick(i: &mut Item) {
    stages(i)[0].status = StageStatus::Done;
}
fn rotate(i: &mut Item) {
    stages(i).rotate_left(1);
}
fn drop_link(i: &mut Item) {
    i.resources.remove(0);
}
fn annotate(i: &mut Item) {
    i.resources[0].note = Some("text".into());
}
fn convert(i: &mut Item) {
    i.kind = Kind::Note;
    i.todo = None;
}
fn unchanged(_: &mut Item) {}

#[test]
fn disjoint_stage_removals_park_local_and_preserve_exact_remote() {
    let base = Item::parse(BASE.as_bytes()).unwrap();
    let mut local = base.clone();
    stages(&mut local).truncate(1);
    local.body = "local body edit".into();
    let mut remote = base.clone();
    drop_first(&mut remote);
    remote.title = "remote rename".into();
    local.normalize();
    remote.normalize();
    let local = String::from_utf8(local.to_bytes()).unwrap();
    let remote = String::from_utf8(remote.to_bytes()).unwrap().replacen(
        "+++\n",
        "+++\r\n# remote spelling\r\n",
        1,
    );
    for text in [BASE, &local, &remote] {
        assert!(Item::parse(text.as_bytes()).unwrap().validate().is_empty());
    }
    let result = merge3(
        DocKind::Item,
        Some(BASE.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
    );
    assert_eq!(result.bytes, remote.as_bytes());
    assert!(Item::parse(&result.bytes).unwrap().validate().is_empty());
    assert_eq!(
        result.conflicts,
        [Conflict {
            key: "*".into(),
            local: Some(local),
            remote: Some(remote)
        }]
    );
}
fn add_stage(i: &mut Item, id: &str) {
    let mut s = todo(i).stage("stage1").unwrap().clone();
    s.id = id.into();
    stages(i).push(s);
}

#[test]
fn reordered_stage_surviving_delete_vs_edit_keeps_its_position() {
    let mut base = Item::parse(BASE.as_bytes()).unwrap();
    add_stage(&mut base, "stage3");
    let mut local = base.clone();
    tick(&mut local);
    stages(&mut local).swap(0, 1);
    let mut remote = base.clone();
    drop_first(&mut remote);
    remote.title = "renamed".into();
    let mut expected = local.clone();
    expected.title = remote.title.clone();
    assert_item(
        "edited and moved survivor",
        Some(&base.to_bytes()),
        &local.to_bytes(),
        &remote.to_bytes(),
        expected.clone(),
        &[],
    );
    let mut extra = stages(&mut base)[0].clone();
    extra.id = "added1".into();
    stages(&mut remote).push(extra.clone());
    stages(&mut expected).push(extra);
    for (mine, theirs) in [(&local, &remote), (&remote, &local)] {
        assert_item(
            "moved survivor and other-side addition",
            Some(&base.to_bytes()),
            &mine.to_bytes(),
            &theirs.to_bytes(),
            expected.clone(),
            &[],
        );
    }
}

#[test]
fn field_only_survivor_can_follow_an_addition_when_its_inherited_gap_is_gone() {
    let mut base = Item::parse(BASE.as_bytes()).unwrap();
    add_stage(&mut base, "stage3");
    stages(&mut base).swap(0, 1); // B, A, C

    let mut reordered = base.clone();
    stages(&mut reordered).remove(1);
    stages(&mut reordered).reverse(); // C, B
    let mut edited = base.clone();
    add_stage(&mut edited, "added1");
    stages(&mut edited)[1].status = StageStatus::Done; // B, edited A, C, D

    let mut expected = reordered.clone();
    stages(&mut expected).push(stages(&mut edited)[3].clone());
    stages(&mut expected).push(stages(&mut edited)[1].clone());
    for (local, remote) in [(&reordered, &edited), (&edited, &reordered)] {
        assert_item(
            "field edit and addition do not veto the other reorder",
            Some(&base.to_bytes()),
            &local.to_bytes(),
            &remote.to_bytes(),
            expected.clone(),
            &[],
        );
    }
}

#[test]
fn named_entry_identity_and_order_cases() {
    type Edit = fn(&mut Item);
    let cases: &[(&str, Edit, Edit, Edit)] = &[
        (
            "stage removed on both sides",
            drop_first,
            drop_first,
            drop_first,
        ),
        (
            "stage removed only locally",
            drop_first,
            unchanged,
            drop_first,
        ),
        (
            "stage removed only remotely",
            unchanged,
            drop_first,
            drop_first,
        ),
        (
            "stage removed locally but ticked remotely",
            drop_first,
            tick,
            tick,
        ),
        (
            "stage removed remotely but ticked locally goes last",
            tick,
            drop_first,
            |i| {
                tick(i);
                rotate(i);
            },
        ),
        ("reordered remotely and ticked locally", tick, rotate, |i| {
            tick(i);
            rotate(i);
        }),
        ("reordered locally and ticked remotely", rotate, tick, |i| {
            tick(i);
            rotate(i);
        }),
        ("same reorder on both sides", rotate, rotate, rotate),
        (
            "one-sided insertion keeps its position",
            |i| {
                add_stage(i, "local1");
                stages(i).swap(1, 2);
            },
            tick,
            |i| {
                add_stage(i, "local1");
                stages(i).swap(1, 2);
                tick(i);
            },
        ),
        (
            "local reorder survives remote addition",
            rotate,
            |i| add_stage(i, "added1"),
            |i| {
                rotate(i);
                add_stage(i, "added1");
            },
        ),
        (
            "new stages follow remote then local order",
            |i| {
                add_stage(i, "local1");
                add_stage(i, "local2");
            },
            |i| {
                add_stage(i, "other1");
                rotate(i);
            },
            |i| {
                add_stage(i, "other1");
                rotate(i);
                add_stage(i, "local1");
                add_stage(i, "local2");
            },
        ),
        (
            "same id inserted with independent optional fields",
            |i| {
                add_stage(i, "added1");
                stages(i)[2].note = Some("memo".into());
            },
            |i| {
                add_stage(i, "added1");
                stages(i)[2].updated = Some(i.created);
            },
            |i| {
                add_stage(i, "added1");
                stages(i)[2].note = Some("memo".into());
                stages(i)[2].updated = Some(i.created);
            },
        ),
        (
            "resource removed versus unchanged",
            drop_link,
            unchanged,
            drop_link,
        ),
        (
            "resource removed versus edited",
            drop_link,
            annotate,
            annotate,
        ),
        (
            "edited resource kept after remote survivors",
            annotate,
            drop_link,
            |i| {
                annotate(i);
                i.resources.swap(0, 1);
            },
        ),
        (
            "reordered resources keep their edits by id",
            annotate,
            |i| i.resources.swap(0, 1),
            |i| {
                annotate(i);
                i.resources.swap(0, 1);
            },
        ),
        (
            "convert to note concurrently with edits outside todo",
            convert,
            annotate,
            |i| {
                convert(i);
                annotate(i);
            },
        ),
    ];
    let base = Item::parse(BASE.as_bytes()).unwrap();
    for &(name, l, r, expected) in cases {
        let apply = |change: Edit| {
            let mut item = base.clone();
            change(&mut item);
            item
        };
        let mut local = apply(l);
        local.title = "local".into();
        let mut remote = apply(r);
        remote.body = "remote".into();
        let mut expected = apply(expected);
        expected.title = local.title.clone();
        expected.body = remote.body.clone();
        assert_item(
            name,
            Some(BASE.as_bytes()),
            &local.to_bytes(),
            &remote.to_bytes(),
            expected,
            &[],
        );
    }
}

#[test]
fn reopening_is_an_edit_even_when_remote_keeps_cancelled() {
    let base = edit(&[("state = 'open'", "state = 'cancelled'")]);
    let remote = base.replace("'not_started'", "'done'");
    let mut expected = Item::parse(remote.as_bytes()).unwrap();
    todo(&mut expected).state = TodoState::Open;
    assert_item(
        "reopen",
        Some(base.as_bytes()),
        BASE.as_bytes(),
        remote.as_bytes(),
        expected,
        &[],
    );
}

#[test]
fn no_base_merges_required_and_optional_fields_separately() {
    let local = edit(&[
        ("title = 'base'", "title = 'local'"),
        ("due = 2026-12-25\n", ""),
    ]);
    let remote = edit(&[("workflow = 'simple'\n", "")]);
    assert_item(
        "no base",
        None,
        local.as_bytes(),
        remote.as_bytes(),
        Item::parse(BASE.as_bytes()).unwrap(),
        &[("title", Some("local"), Some("base"))],
    );
}

#[test]
fn special_table_keys_in_item_conflicts_retain_their_type() {
    let l = edit(&[("weight = 10", "weight = {'$__toml_private_datetime' = 1}")]);
    let r = edit(&[("weight = 10", "weight = {'$__toml_private_datetime' = 2}")]);
    let result = merge3(
        DocKind::Item,
        Some(BASE.as_bytes()),
        l.as_bytes(),
        r.as_bytes(),
    );
    assert_eq!(
        Item::parse(&result.bytes).unwrap().extra,
        Item::parse(r.as_bytes()).unwrap().extra
    );
    assert_eq!(result.conflicts.len(), 1);
    let c = &result.conflicts[0];
    assert_eq!(c.key, "weight");
    for (text, n) in [(&c.local, "1"), (&c.remote, "2")] {
        let text = text.as_ref().unwrap();
        assert!(
            text.contains("$__toml_private_datetime") && text.contains(n),
            "{text}"
        );
    }
}

#[test]
fn item_extra_nan_sign_is_not_an_edit_against_removal() {
    let base = edit(&[("weight = 10", "weight = {nested = [-nan]}")]);
    let local = base
        .replace("[-nan]", "[nan]")
        .replace("title = 'base'", "title = 'local'");
    let remote = edit(&[("weight = 10\n", ""), ("last\0", "remote body")]);
    let mut expected = Item::parse(remote.as_bytes()).unwrap();
    expected.title = "local".into();
    assert_item(
        "NaN spelling",
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
        expected,
        &[],
    );
}

#[test]
fn removing_a_todo_while_its_stages_change_keeps_the_remote_shape() {
    let mut note = Item::parse(BASE.as_bytes()).unwrap();
    convert(&mut note);
    note.title = "separate edit".into();
    let mut edited = Item::parse(BASE.as_bytes()).unwrap();
    tick(&mut edited);
    edited.body = "another edit".into();
    for (local, remote) in [(&note, &edited), (&edited, &note)] {
        let result = merge3(
            DocKind::Item,
            Some(BASE.as_bytes()),
            &local.to_bytes(),
            &remote.to_bytes(),
        );
        let mut expected = remote.clone();
        expected.title.clone_from(&note.title);
        expected.body.clone_from(&edited.body);
        expected.normalize();
        assert_eq!(result.bytes, expected.to_bytes());
        assert_eq!(result.conflicts.len(), 1);
        let conflict = &result.conflicts[0];
        assert_eq!(conflict.key, "todo");
        for (side, text) in [(local, &conflict.local), (remote, &conflict.remote)] {
            let mut side = side.clone();
            side.normalize();
            let bytes = side.to_bytes();
            let (front, _) =
                noted_core::frontmatter::split(std::str::from_utf8(&bytes).unwrap()).unwrap();
            let table: toml::Table = toml::from_str(front).unwrap();
            assert_eq!(*text, table.get("todo").map(ToString::to_string));
        }
    }
}

#[test]
fn archive_and_timestamp_conflicts_name_the_written_values() {
    let lhash = format!("sha256:{}", "1".repeat(64));
    let rhash = format!("sha256:{}", "2".repeat(64));
    let link =
        |hash: &str, stamp: &str| format!("size = 8\narchive = '{hash}'\narchived_at = '{stamp}'");
    let lt = "1969-12-31T23:59:59.9Z";
    let rt = "2026-01-01T00:00:00.9Z";
    let local = edit(&[("size = 8", &link(&lhash, lt))]);
    let remote = edit(&[("size = 8", &link(&rhash, rt))]);
    assert_item(
        "archive fields",
        Some(BASE.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
        Item::parse(remote.as_bytes()).unwrap(),
        &[
            ("resources[res001].archive", Some(&lhash), Some(&rhash)),
            (
                "resources[res001].archived_at",
                Some("1969-12-31T23:59:59Z"),
                Some("2026-01-01T00:00:00Z"),
            ),
        ],
    );
}

#[test]
fn concurrent_creations_of_different_kinds_keep_the_winning_kind_and_table() {
    let todo = Item::parse(BASE.as_bytes()).unwrap();
    let mut note = todo.clone();
    convert(&mut note);
    for (l, r, lt, rt) in [
        (&note, &todo, "note", "todo"),
        (&todo, &note, "todo", "note"),
    ] {
        assert_item(
            "kind collision",
            None,
            &l.to_bytes(),
            &r.to_bytes(),
            r.clone(),
            &[("kind", Some(lt), Some(rt))],
        );
    }
}

// --- file resources (v1.3, D44; §7.3 "Item") ---

const H1: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const H2: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const H3: &str = "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

const FILE_TAIL: &str = "url = 'https://example.org/b'\n+++";

fn file_entry(id: &str, hash: &str, title: &str) -> String {
    format!("[[resources]]\nid = '{id}'\nfile = '{hash}'\ntitle = '{title}'\n")
}

// BASE with a third resource, a file, after the two links.
fn file_base() -> String {
    let tail = format!(
        "url = 'https://example.org/b'\n{}+++",
        file_entry("resfil", H1, "slides.pdf")
    );
    edit(&[(FILE_TAIL, &tail)])
}

fn without_resource(text: &str, id: &str) -> String {
    let entry = text
        .split("[[resources]]\n")
        .find(|part| part.starts_with(&format!("id = '{id}'")))
        .unwrap();
    let cut = entry.split_once("+++").map_or(entry, |(head, _)| head);
    text.replacen(&format!("[[resources]]\n{cut}"), "", 1)
}

fn with_entry(text: &str, entry: &str) -> String {
    assert_eq!(text.matches("\n+++\n\nfirst").count(), 1);
    text.replacen("+++\n\nfirst", &format!("{entry}+++\n\nfirst"), 1)
}

fn retitled(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

fn conflict_free(
    name: &str,
    base: &str,
    local: &str,
    remote: &str,
    expected: &str,
    texts: &[Texts<'_>],
) {
    assert_item(
        name,
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
        Item::parse(expected.as_bytes()).unwrap(),
        texts,
    );
}

// One side equals the base or both sides are equal: `merge3` returns the bytes of a side as they
// are (§7.3 shortcuts), so the result is that side's text, not the canonical writing.
fn shortcut(name: &str, base: &str, local: &str, remote: &str, expected: &str) {
    assert_eq!(
        merge3(
            DocKind::Item,
            Some(base.as_bytes()),
            local.as_bytes(),
            remote.as_bytes()
        ),
        noted_core::Merged {
            bytes: expected.as_bytes().to_vec(),
            conflicts: Vec::new(),
        },
        "{name}"
    );
    assert!(
        Item::parse(expected.as_bytes())
            .unwrap()
            .validate()
            .is_empty()
    );
}

fn resource_ids(bytes: &[u8]) -> Vec<String> {
    Item::parse(bytes)
        .unwrap()
        .resources
        .iter()
        .map(|r| r.id.clone())
        .collect()
}

#[test]
fn two_devices_that_attach_different_files_keep_both_resources_remote_first() {
    let base = file_base();
    let local = with_entry(&base, &file_entry("resloc", H2, "mine.pdf"));
    let remote = with_entry(&base, &file_entry("resrem", H3, "theirs.pdf"));
    let expected = with_entry(&remote, &file_entry("resloc", H2, "mine.pdf"));
    conflict_free("two attaches", &base, &local, &remote, &expected, &[]);
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
    );
    assert_eq!(
        resource_ids(&merged.bytes),
        ["res001", "res002", "resfil", "resrem", "resloc"]
    );
    // The other way round: the sides swap, and so does the order of the new entries.
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        remote.as_bytes(),
        local.as_bytes(),
    );
    assert_eq!(
        resource_ids(&merged.bytes),
        ["res001", "res002", "resfil", "resloc", "resrem"]
    );
    assert!(merged.conflicts.is_empty());

    // The same file attached under one id on both sides is one resource.
    let same = with_entry(&base, &file_entry("resnew", H2, "same.pdf"));
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        same.as_bytes(),
        same.as_bytes(),
    );
    assert_eq!(resource_ids(&merged.bytes).len(), 4);
}

#[test]
fn both_devices_that_retitle_one_file_resource_follow_the_scalar_rule() {
    let base = file_base();
    let local = retitled(&base, "title = 'slides.pdf'", "title = 'Kickoff'");
    let remote = retitled(&base, "title = 'slides.pdf'", "title = 'Review'");
    conflict_free(
        "title on both sides",
        &base,
        &local,
        &remote,
        &remote,
        &[("resources[resfil].title", Some("Kickoff"), Some("Review"))],
    );
    // The same new title on both sides is no conflict.
    shortcut("same title", &base, &local, &local, &local);
    // One side retitles, the other leaves the title: the change is taken, in both directions.
    shortcut("local retitles", &base, &local, &base, &local);
    shortcut("remote retitles", &base, &base, &local, &local);
}

#[test]
fn removing_a_file_resource_against_a_new_title_keeps_the_resource_with_the_title() {
    let base = file_base();
    let removed = without_resource(&base, "resfil");
    assert_eq!(resource_ids(removed.as_bytes()), ["res001", "res002"]);
    let retitled = retitled(&base, "title = 'slides.pdf'", "title = 'Kickoff'");
    conflict_free("local removes", &base, &removed, &retitled, &retitled, &[]);
    conflict_free("remote removes", &base, &retitled, &removed, &retitled, &[]);
    // Removed on one side and untouched on the other: removed.
    shortcut("remove alone", &base, &removed, &base, &removed);
    shortcut("remove alone, other way", &base, &base, &removed, &removed);
}

#[test]
fn a_new_file_and_a_new_title_are_each_taken_once() {
    let base = file_base();
    let new_file = retitled(&base, H1, H2);
    let new_title = retitled(&base, "title = 'slides.pdf'", "title = 'Kickoff'");
    let both = retitled(&new_file, "title = 'slides.pdf'", "title = 'Kickoff'");
    for (name, local, remote) in [
        ("file local, title remote", &new_file, &new_title),
        ("title local, file remote", &new_title, &new_file),
    ] {
        conflict_free(name, &base, local, remote, &both, &[]);
        let merged = merge3(
            DocKind::Item,
            Some(base.as_bytes()),
            local.as_bytes(),
            remote.as_bytes(),
        );
        let text = String::from_utf8(merged.bytes).unwrap();
        assert_eq!(text.matches(H2).count(), 1, "{name}");
        assert_eq!(text.matches(H1).count(), 0, "{name}");
        assert_eq!(text.matches("title = \"Kickoff\"").count(), 1, "{name}");
        assert_eq!(text.matches("id = \"resfil\"").count(), 1, "{name}");
        assert_eq!(text.matches("file =").count(), 1, "{name}");
    }
}

#[test]
fn a_new_file_against_the_removal_of_the_resource_keeps_the_resource_with_the_new_file() {
    let base = file_base();
    let new_file = retitled(&base, H1, H2);
    let removed = without_resource(&base, "resfil");
    conflict_free("local removes", &base, &removed, &new_file, &new_file, &[]);
    conflict_free("remote removes", &base, &new_file, &removed, &new_file, &[]);
}

#[test]
fn two_new_hashes_for_one_file_resource_take_the_remote_one_and_name_the_key() {
    let base = file_base();
    let local = retitled(&base, H1, H2);
    let remote = retitled(&base, H1, H3);
    conflict_free(
        "file on both sides",
        &base,
        &local,
        &remote,
        &remote,
        &[("resources[resfil].file", Some(H2), Some(H3))],
    );
}

fn unmergeable(name: &str, base: &str, local: &str, remote: &str) {
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
    );
    assert_eq!(
        merged,
        merge3(
            DocKind::Item,
            Some(base.as_bytes()),
            local.as_bytes(),
            remote.as_bytes()
        ),
        "{name}: repeat"
    );
    assert_eq!(merged.bytes, remote.as_bytes(), "{name}: the remote bytes");
    assert_eq!(
        merged.conflicts,
        [Conflict {
            key: "*".into(),
            local: Some(local.into()),
            remote: Some(remote.into()),
        }],
        "{name}: one conflict that parks the whole local file"
    );
    assert!(
        Item::parse(&merged.bytes).unwrap().validate().is_empty(),
        "{name}: the kept bytes are valid"
    );
}

#[test]
fn a_link_that_becomes_a_file_against_an_edit_of_its_url_is_unmergeable() {
    let as_file = edit(&[(
        "id = 'res001'\nurl = 'https://example.org/a'\n",
        &format!("id = 'res001'\nfile = '{H2}'\n"),
    )]);
    let new_url = edit(&[(
        "url = 'https://example.org/a'",
        "url = 'https://example.org/a2'",
    )]);
    assert!(
        Item::parse(as_file.as_bytes())
            .unwrap()
            .validate()
            .is_empty()
    );
    // The local side is the file: the url of the remote side is the one that wins (the scalar
    // rule), `file` is the local side's, and the result would carry both keys.
    unmergeable("local is the file", BASE, &as_file, &new_url);

    // A file turned into a link while the other side names another hash: the result would
    // carry both keys, too.
    let base = file_base();
    let to_link = retitled(
        &base,
        &format!("file = '{H1}'"),
        "url = 'https://example.org/c'",
    );
    let new_hash = retitled(&base, H1, H2);
    unmergeable("file to link", &base, &to_link, &new_hash);
}

#[test]
fn when_the_remote_side_changed_the_kind_the_scalar_rule_gives_a_valid_resource_and_a_conflict() {
    // The remote values win on a conflict. With the kind change on the remote side they are
    // consistent, so the result is the remote resource, the local edit is a conflict that parks
    // the local file, and nothing is unmergeable.
    let as_file = edit(&[(
        "id = 'res001'\nurl = 'https://example.org/a'\n",
        &format!("id = 'res001'\nfile = '{H2}'\n"),
    )]);
    let new_url = edit(&[(
        "url = 'https://example.org/a'",
        "url = 'https://example.org/a2'",
    )]);
    let merged = merge3(
        DocKind::Item,
        Some(BASE.as_bytes()),
        new_url.as_bytes(),
        as_file.as_bytes(),
    );
    assert_eq!(
        merged.conflicts,
        [Conflict {
            key: "resources[res001].url".into(),
            local: Some("https://example.org/a2".into()),
            remote: Some(String::new()),
        }]
    );
    let item = Item::parse(&merged.bytes).unwrap();
    assert_eq!(item.validate(), []);
    assert_eq!(item.resources[0].url, "");
    assert_eq!(
        item.resources[0].file,
        Some(H2.strip_prefix("sha256:").unwrap().parse().unwrap())
    );

    let base = file_base();
    let to_link = retitled(
        &base,
        &format!("file = '{H1}'"),
        "url = 'https://example.org/c'",
    );
    let new_hash = retitled(&base, H1, H2);
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        new_hash.as_bytes(),
        to_link.as_bytes(),
    );
    assert_eq!(
        merged.conflicts,
        [Conflict {
            key: "resources[resfil].file".into(),
            local: Some(H2.into()),
            remote: None,
        }]
    );
    let item = Item::parse(&merged.bytes).unwrap();
    assert_eq!(item.validate(), []);
    assert_eq!(item.resources[2].url, "https://example.org/c");
    assert_eq!(item.resources[2].file, None);
}

#[test]
fn a_link_that_becomes_a_file_while_the_other_side_leaves_it_merges_without_a_conflict() {
    let as_file = edit(&[(
        "id = 'res001'\nurl = 'https://example.org/a'\n",
        &format!("id = 'res001'\nfile = '{H2}'\n"),
    )]);
    shortcut("local converts", BASE, &as_file, BASE, &as_file);
    shortcut("remote converts", BASE, BASE, &as_file, &as_file);
    // A change of another key of that resource and the conversion merge: the kind is the
    // converting side's, and the title is the other side's.
    let retitled = edit(&[("title = 'link'", "title = 'renamed'")]);
    let expected = as_file.replace("title = 'link'", "title = 'renamed'");
    conflict_free(
        "convert and retitle",
        BASE,
        &as_file,
        &retitled,
        &expected,
        &[],
    );
    conflict_free(
        "retitle and convert",
        BASE,
        &retitled,
        &as_file,
        &expected,
        &[],
    );
}

fn variant(n: usize) -> Option<String> {
    let entry = match n {
        0 => return None,
        1 => "url = 'https://example.org/1'\n".to_owned(),
        2 => "url = 'https://example.org/1'\ntitle = 't'\n".to_owned(),
        3 => format!("file = '{H1}'\n"),
        4 => format!("file = '{H1}'\ntitle = 'a'\n"),
        5 => format!("file = '{H2}'\ntitle = 'a'\n"),
        6 => format!("file = '{H2}'\ntitle = 'b'\n"),
        _ => "url = 'https://example.org/2'\nnote = 'n'\n".to_owned(),
    };
    Some(format!("[[resources]]\nid = 'resvar'\n{entry}"))
}

#[test]
fn every_merged_resource_of_link_and_file_variants_is_valid_or_the_unmergeable_pair() {
    let doc = |n: usize| match variant(n) {
        Some(entry) => with_entry(BASE, &entry),
        None => BASE.to_owned(),
    };
    let mut unmergeable_cases = 0;
    let mut merged_cases = 0;
    for b in 0..8 {
        for l in 0..8 {
            for r in 0..8 {
                let (base, local, remote) = (doc(b), doc(l), doc(r));
                let merged = merge3(
                    DocKind::Item,
                    Some(base.as_bytes()),
                    local.as_bytes(),
                    remote.as_bytes(),
                );
                let name = format!("base {b}, local {l}, remote {r}");
                let parsed = Item::parse(&merged.bytes)
                    .unwrap_or_else(|e| panic!("{name}: the result does not parse: {e}"));
                assert_eq!(parsed.validate(), [], "{name}");
                for resource in &parsed.resources {
                    assert!(
                        resource.url.is_empty() != resource.file.is_none(),
                        "{name}: exactly one of url and file"
                    );
                }
                if merged.conflicts.iter().any(|c| c.key == "*") {
                    unmergeable_cases += 1;
                    assert_eq!(merged.bytes, remote.as_bytes(), "{name}");
                    assert_eq!(merged.conflicts.len(), 1, "{name}");
                } else {
                    merged_cases += 1;
                    let canonical = parsed.to_bytes();
                    let raw_shortcut = local == remote || base == remote || base == local;
                    if !raw_shortcut {
                        assert_eq!(merged.bytes, canonical, "{name}: canonical bytes");
                    }
                }
            }
        }
    }
    assert!(
        unmergeable_cases > 0,
        "the loop reaches the unmergeable case"
    );
    assert!(merged_cases > unmergeable_cases);
}

// --- repository resources (M12, D50; §4.2, §7.3 "Item") ---

const REPO: &str = "git@example.org:team/noted_rs.git";
const PIN1: &str = "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4";
const PIN2: &str = "0123456789abcdef0123456789abcdef01234567";

fn repo_entry(id: &str, git: &str, git_ref: Option<&str>, title: &str) -> String {
    let mut entry = format!("[[resources]]\nid = '{id}'\ngit = '{git}'\n");
    if let Some(git_ref) = git_ref {
        entry.push_str(&format!("git_ref = '{git_ref}'\n"));
    }
    entry.push_str(&format!("title = '{title}'\n"));
    entry
}

// BASE with a third resource, a repository on `main`, after the two links.
fn repo_base() -> String {
    let tail = format!(
        "url = 'https://example.org/b'\n{}+++",
        repo_entry("resrep", REPO, Some("main"), "code")
    );
    edit(&[(FILE_TAIL, &tail)])
}

fn triple_record(git: &str, git_ref: Option<&str>, git_pin: Option<&str>) -> String {
    let mut text = format!("git = \"{git}\"");
    if let Some(git_ref) = git_ref {
        text.push_str(&format!("\ngit_ref = \"{git_ref}\""));
    }
    if let Some(git_pin) = git_pin {
        text.push_str(&format!("\ngit_pin = \"{git_pin}\""));
    }
    text
}

fn repository(bytes: &[u8], id: &str) -> (Option<String>, Option<String>, Option<String>) {
    let item = Item::parse(bytes).unwrap();
    let r = item.resources.iter().find(|r| r.id == id).unwrap();
    (r.git.clone(), r.git_ref.clone(), r.git_pin.clone())
}

#[test]
fn a_branch_on_one_side_and_a_title_on_the_other_are_each_taken_once() {
    let base = repo_base();
    let new_branch = retitled(&base, "git_ref = 'main'", "git_ref = 'dev'");
    let new_title = retitled(&base, "title = 'code'", "title = 'Source'");
    let both = retitled(&new_branch, "title = 'code'", "title = 'Source'");
    for (name, local, remote) in [
        ("branch local, title remote", &new_branch, &new_title),
        ("title local, branch remote", &new_title, &new_branch),
    ] {
        conflict_free(name, &base, local, remote, &both, &[]);
        let merged = merge3(
            DocKind::Item,
            Some(base.as_bytes()),
            local.as_bytes(),
            remote.as_bytes(),
        );
        let text = String::from_utf8(merged.bytes).unwrap();
        assert_eq!(text.matches("git = ").count(), 1, "{name}");
        assert_eq!(text.matches("git_ref = \"dev\"").count(), 1, "{name}");
        assert_eq!(text.matches("git_ref = \"main\"").count(), 0, "{name}");
        assert_eq!(text.matches("title = \"Source\"").count(), 1, "{name}");
    }
    // One side changes, the other leaves the resource: the change is taken, in both directions.
    shortcut("local moves", &base, &new_branch, &base, &new_branch);
    shortcut("remote moves", &base, &base, &new_branch, &new_branch);
    shortcut("same branch", &base, &new_branch, &new_branch, &new_branch);
}

#[test]
fn a_branch_moved_on_both_devices_takes_the_remote_triple_and_names_the_key_git() {
    let base = repo_base();
    let local = retitled(&base, "git_ref = 'main'", "git_ref = 'dev'");
    let remote = retitled(&base, "git_ref = 'main'", "git_ref = 'next'");
    let (l, r) = (
        triple_record(REPO, Some("dev"), None),
        triple_record(REPO, Some("next"), None),
    );
    conflict_free(
        "branch on both sides",
        &base,
        &local,
        &remote,
        &remote,
        &[("resources[resrep].git", Some(&l), Some(&r))],
    );
    // An unrelated title beside the conflict is taken as it is.
    let titled = retitled(&local, "title = 'code'", "title = 'Source'");
    let expected = retitled(&remote, "title = 'code'", "title = 'Source'");
    conflict_free(
        "branch on both sides, title local",
        &base,
        &titled,
        &remote,
        &expected,
        &[("resources[resrep].git", Some(&l), Some(&r))],
    );
}

#[test]
fn a_pin_never_goes_with_a_branch_it_was_not_made_from() {
    let base = repo_base();
    let pinned = retitled(
        &base,
        "git_ref = 'main'\n",
        &format!("git_ref = 'main'\ngit_pin = '{PIN1}'\n"),
    );
    let moved = retitled(&base, "git_ref = 'main'", "git_ref = 'dev'");
    // Both sides changed the triple: it is one value, the remote one wins, and the pin of the
    // local side does not follow the branch of the remote side.
    let (l, r) = (
        triple_record(REPO, Some("main"), Some(PIN1)),
        triple_record(REPO, Some("dev"), None),
    );
    conflict_free(
        "pin local, branch remote",
        &base,
        &pinned,
        &moved,
        &moved,
        &[("resources[resrep].git", Some(&l), Some(&r))],
    );
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        pinned.as_bytes(),
        moved.as_bytes(),
    );
    assert_eq!(
        repository(&merged.bytes, "resrep"),
        (Some(REPO.into()), Some("dev".into()), None)
    );
    // The other way round: the pin is the remote side's, with its own branch.
    let (l, r) = (
        triple_record(REPO, Some("dev"), None),
        triple_record(REPO, Some("main"), Some(PIN1)),
    );
    conflict_free(
        "branch local, pin remote",
        &base,
        &moved,
        &pinned,
        &pinned,
        &[("resources[resrep].git", Some(&l), Some(&r))],
    );

    // A pin against the title of the resource: both are taken, with no conflict.
    let new_title = retitled(&base, "title = 'code'", "title = 'Source'");
    let both = retitled(&pinned, "title = 'code'", "title = 'Source'");
    conflict_free("pin and title", &base, &pinned, &new_title, &both, &[]);
    conflict_free("title and pin", &base, &new_title, &pinned, &both, &[]);

    // A pin that moves on one side only is taken whole, with its branch.
    let repinned = retitled(&pinned, PIN1, PIN2);
    conflict_free(
        "repin against a title",
        &pinned,
        &repinned,
        &retitled(&pinned, "title = 'code'", "title = 'Source'"),
        &retitled(&repinned, "title = 'code'", "title = 'Source'"),
        &[],
    );
}

#[test]
fn removing_a_repository_against_a_new_branch_keeps_the_resource_with_the_branch() {
    let base = repo_base();
    let removed = without_resource(&base, "resrep");
    assert_eq!(resource_ids(removed.as_bytes()), ["res001", "res002"]);
    let moved = retitled(&base, "git_ref = 'main'", "git_ref = 'dev'");
    conflict_free("local removes", &base, &removed, &moved, &moved, &[]);
    conflict_free("remote removes", &base, &moved, &removed, &moved, &[]);
    // A retitle against the removal keeps the resource too, with the same triple.
    let new_title = retitled(&base, "title = 'code'", "title = 'Source'");
    conflict_free("title", &base, &removed, &new_title, &new_title, &[]);
    // Removed on one side and untouched on the other: removed.
    shortcut("remove alone", &base, &removed, &base, &removed);
    shortcut("remove alone, other way", &base, &base, &removed, &removed);
}

#[test]
fn a_git_ref_added_on_one_side_only_is_taken_with_the_address() {
    let base = retitled(&repo_base(), "git_ref = 'main'\n", "");
    assert_eq!(
        repository(base.as_bytes(), "resrep"),
        (Some(REPO.into()), None, None)
    );
    let with_ref = retitled(&base, "title = 'code'", "git_ref = 'main'\ntitle = 'code'");
    let new_title = retitled(&base, "title = 'code'", "title = 'Source'");
    let both = retitled(&with_ref, "title = 'code'", "title = 'Source'");
    conflict_free("ref local", &base, &with_ref, &new_title, &both, &[]);
    conflict_free("ref remote", &base, &new_title, &with_ref, &both, &[]);
    shortcut("ref alone", &base, &with_ref, &base, &with_ref);
}

#[test]
fn two_devices_that_add_repositories_keep_both_and_one_id_with_two_addresses_conflicts() {
    let base = repo_base();
    let a = "https://example.org/a.git";
    let b = "https://example.org/b.git";
    let local = with_entry(&base, &repo_entry("resloc", a, None, "a"));
    let remote = with_entry(&base, &repo_entry("resrem", b, None, "b"));
    let expected = with_entry(&remote, &repo_entry("resloc", a, None, "a"));
    conflict_free("two repositories", &base, &local, &remote, &expected, &[]);
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
    );
    assert_eq!(
        resource_ids(&merged.bytes),
        ["res001", "res002", "resrep", "resrem", "resloc"]
    );

    // One id added on both sides with two addresses: the triple is one value, the remote wins.
    let local = with_entry(BASE, &repo_entry("resnew", a, Some("main"), "x"));
    let remote = with_entry(BASE, &repo_entry("resnew", b, None, "x"));
    let (l, r) = (
        triple_record(a, Some("main"), None),
        triple_record(b, None, None),
    );
    conflict_free(
        "one id, two addresses",
        BASE,
        &local,
        &remote,
        &remote,
        &[("resources[resnew].git", Some(&l), Some(&r))],
    );
}

#[test]
fn a_link_that_becomes_a_repository_merges_as_the_kind_the_scalar_rule_gives() {
    let as_repo = edit(&[(
        "id = 'res001'\nurl = 'https://example.org/a'\n",
        &format!("id = 'res001'\ngit = '{REPO}'\n"),
    )]);
    shortcut("local converts", BASE, &as_repo, BASE, &as_repo);
    shortcut("remote converts", BASE, BASE, &as_repo, &as_repo);
    let retitled_link = edit(&[("title = 'link'", "title = 'renamed'")]);
    let expected = as_repo.replace("title = 'link'", "title = 'renamed'");
    conflict_free(
        "convert and retitle",
        BASE,
        &as_repo,
        &retitled_link,
        &expected,
        &[],
    );
    conflict_free(
        "retitle and convert",
        BASE,
        &retitled_link,
        &as_repo,
        &expected,
        &[],
    );

    // When the remote side converted, its kind wins over a local edit of the url.
    let new_url = edit(&[(
        "url = 'https://example.org/a'",
        "url = 'https://example.org/a2'",
    )]);
    let merged = merge3(
        DocKind::Item,
        Some(BASE.as_bytes()),
        new_url.as_bytes(),
        as_repo.as_bytes(),
    );
    assert_eq!(
        merged.conflicts,
        [Conflict {
            key: "resources[res001].url".into(),
            local: Some("https://example.org/a2".into()),
            remote: Some(String::new()),
        }]
    );
    let item = Item::parse(&merged.bytes).unwrap();
    assert_eq!(item.validate(), []);
    assert_eq!(item.resources[0].url, "");
    assert_eq!(item.resources[0].git.as_deref(), Some(REPO));
}

#[test]
fn a_result_with_two_kinds_or_none_is_the_unmergeable_pair() {
    // The local side turned the link into a repository, the remote side edited its url: the url
    // of the remote side wins and the result would carry both keys.
    let as_repo = edit(&[(
        "id = 'res001'\nurl = 'https://example.org/a'\n",
        &format!("id = 'res001'\ngit = '{REPO}'\n"),
    )]);
    let new_url = edit(&[(
        "url = 'https://example.org/a'",
        "url = 'https://example.org/a2'",
    )]);
    unmergeable(
        "link to repository against a new url",
        BASE,
        &as_repo,
        &new_url,
    );

    // A repository turned into a link against a new branch: the triple of the remote side wins.
    let base = repo_base();
    let to_link = retitled(
        &base,
        &format!("git = '{REPO}'\ngit_ref = 'main'\n"),
        "url = 'https://example.org/c'\n",
    );
    let moved = retitled(&base, "git_ref = 'main'", "git_ref = 'dev'");
    unmergeable("repository to link", &base, &to_link, &moved);

    // A link turned into a file on one side and into a repository on the other.
    let as_file = edit(&[(
        "id = 'res001'\nurl = 'https://example.org/a'\n",
        &format!("id = 'res001'\nfile = '{H2}'\n"),
    )]);
    unmergeable("file against repository", BASE, &as_file, &as_repo);
    unmergeable("repository against file", BASE, &as_repo, &as_file);

    // A whole-file edit that gives one resource two kinds, against an unrelated edit.
    let both = edit(&[(
        "id = 'res001'\nurl = 'https://example.org/a'\n",
        &format!("id = 'res001'\nurl = 'https://example.org/a'\ngit = '{REPO}'\n"),
    )]);
    let retitled_link = edit(&[("title = 'link'", "title = 'renamed'")]);
    unmergeable("two kinds written by hand", BASE, &both, &retitled_link);

    // A base that has two kinds, and two sides that each drop one: nothing is left.
    let hand_made = both.clone();
    unmergeable("no kind is left", &hand_made, &as_repo, &BASE.to_owned());
}

#[test]
fn a_stray_git_ref_and_an_unknown_key_beside_git_survive_a_merge() {
    // `git_ref` on a link, with no `git`, is an unknown key: it merges as one.
    let stray = edit(&[(
        "id = 'res001'\nurl = 'https://example.org/a'\n",
        "id = 'res001'\nurl = 'https://example.org/a'\ngit_ref = 'main'\n",
    )]);
    let retitled_link = edit(&[("title = 'link'", "title = 'renamed'")]);
    let expected = stray.replace("title = 'link'", "title = 'renamed'");
    conflict_free(
        "stray ref local",
        BASE,
        &stray,
        &retitled_link,
        &expected,
        &[],
    );
    conflict_free(
        "stray ref remote",
        BASE,
        &retitled_link,
        &stray,
        &expected,
        &[],
    );
    let merged = merge3(
        DocKind::Item,
        Some(BASE.as_bytes()),
        stray.as_bytes(),
        retitled_link.as_bytes(),
    );
    let item = Item::parse(&merged.bytes).unwrap();
    assert_eq!(item.resources[0].git, None);
    assert_eq!(item.resources[0].git_ref, None);
    assert!(!item.needs_schema_3());
    assert_eq!(
        String::from_utf8(merged.bytes)
            .unwrap()
            .matches("git_ref = \"main\"")
            .count(),
        1
    );

    // `git_web` beside `git` is an unknown key too: it merges beside a new branch.
    let base = repo_base();
    let web = retitled(
        &base,
        "title = 'code'",
        "git_web = 'https://example.org/x'\ntitle = 'code'",
    );
    let moved = retitled(&base, "git_ref = 'main'", "git_ref = 'dev'");
    let expected = retitled(&web, "git_ref = 'main'", "git_ref = 'dev'");
    conflict_free("git_web local", &base, &web, &moved, &expected, &[]);
    conflict_free("git_web remote", &base, &moved, &web, &expected, &[]);
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        web.as_bytes(),
        moved.as_bytes(),
    );
    let item = Item::parse(&merged.bytes).unwrap();
    assert!(item.resources[2].extra.contains_key("git_web"));
}

#[test]
fn a_stored_address_that_fails_its_check_merges_and_is_written_back_byte_for_byte() {
    let hostile = "--upload-pack=touch /tmp/x";
    let base = retitled(&repo_base(), REPO, hostile);
    let new_title = retitled(&base, "title = 'code'", "title = 'Source'");
    let moved = retitled(&base, "git_ref = 'main'", "git_ref = 'dev'");
    let both = retitled(&new_title, "git_ref = 'main'", "git_ref = 'dev'");
    conflict_free("hostile address", &base, &new_title, &moved, &both, &[]);
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        new_title.as_bytes(),
        moved.as_bytes(),
    );
    assert_eq!(
        repository(&merged.bytes, "resrep"),
        (Some(hostile.into()), Some("dev".into()), None)
    );
    // Both sides with another hostile address: the remote one wins and is kept as it is.
    let local = retitled(&base, hostile, "file:///etc/passwd");
    let remote = retitled(&base, hostile, "ext::sh -c x");
    let merged = merge3(
        DocKind::Item,
        Some(base.as_bytes()),
        local.as_bytes(),
        remote.as_bytes(),
    );
    assert_eq!(
        repository(&merged.bytes, "resrep"),
        (Some("ext::sh -c x".into()), Some("main".into()), None)
    );
    assert_eq!(merged.conflicts.len(), 1);
    assert_eq!(merged.conflicts[0].key, "resources[resrep].git");
}

fn any_variant(n: usize) -> Option<String> {
    let entry = match n {
        0..=7 => return variant(n),
        8 => format!("git = '{REPO}'\n"),
        9 => format!("git = '{REPO}'\ngit_ref = 'main'\n"),
        10 => format!("git = '{REPO}'\ngit_ref = 'main'\ngit_pin = '{PIN1}'\n"),
        11 => format!("git = '{REPO}'\ngit_ref = 'dev'\ntitle = 't'\n"),
        _ => format!("git = '{REPO}'\ngit_ref = 'main'\ngit_pin = '{PIN2}'\n"),
    };
    Some(format!("[[resources]]\nid = 'resvar'\n{entry}"))
}

#[test]
fn every_merged_resource_of_link_file_and_repository_variants_has_one_kind_and_one_triple() {
    let doc = |n: usize| match any_variant(n) {
        Some(entry) => with_entry(BASE, &entry),
        None => BASE.to_owned(),
    };
    let triple = |bytes: &[u8]| {
        Item::parse(bytes)
            .unwrap()
            .resources
            .iter()
            .find(|r| r.id == "resvar")
            .map(|r| (r.git.clone(), r.git_ref.clone(), r.git_pin.clone()))
            .unwrap_or_default()
    };
    let mut unmergeable_cases = 0;
    let mut merged_cases = 0;
    let mut repositories = 0;
    for b in 0..13 {
        for l in 0..13 {
            for r in 0..13 {
                let (base, local, remote) = (doc(b), doc(l), doc(r));
                let merged = merge3(
                    DocKind::Item,
                    Some(base.as_bytes()),
                    local.as_bytes(),
                    remote.as_bytes(),
                );
                let name = format!("base {b}, local {l}, remote {r}");
                let parsed = Item::parse(&merged.bytes)
                    .unwrap_or_else(|e| panic!("{name}: the result does not parse: {e}"));
                assert_eq!(parsed.validate(), [], "{name}");
                for resource in &parsed.resources {
                    let kinds = usize::from(!resource.url.is_empty())
                        + usize::from(resource.file.is_some())
                        + usize::from(resource.git.is_some());
                    assert_eq!(kinds, 1, "{name}: exactly one of url, file and git");
                    assert!(
                        resource.git.is_some()
                            || (resource.git_ref.is_none() && resource.git_pin.is_none()),
                        "{name}: a ref or a pin only with an address"
                    );
                }
                if merged.conflicts.iter().any(|c| c.key == "*") {
                    unmergeable_cases += 1;
                    assert_eq!(merged.bytes, remote.as_bytes(), "{name}");
                    assert_eq!(merged.conflicts.len(), 1, "{name}");
                } else {
                    merged_cases += 1;
                    let merged_triple = triple(&merged.bytes);
                    if merged_triple.0.is_some() {
                        repositories += 1;
                        let sides = [
                            triple(base.as_bytes()),
                            triple(local.as_bytes()),
                            triple(remote.as_bytes()),
                        ];
                        assert!(
                            sides.contains(&merged_triple),
                            "{name}: the triple is one that a side wrote, not a mix"
                        );
                    }
                    let canonical = parsed.to_bytes();
                    let raw_shortcut = local == remote || base == remote || base == local;
                    if !raw_shortcut {
                        assert_eq!(merged.bytes, canonical, "{name}: canonical bytes");
                    }
                }
            }
        }
    }
    assert!(
        unmergeable_cases > 0,
        "the loop reaches the unmergeable case"
    );
    assert!(merged_cases > unmergeable_cases);
    assert!(repositories > 0, "the loop reaches merged repositories");
}
