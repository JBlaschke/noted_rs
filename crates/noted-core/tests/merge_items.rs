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
