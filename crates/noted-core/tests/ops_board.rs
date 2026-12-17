use noted_core::events::{self, EventKind};
use noted_core::limits::{MAX_BOARD_COLUMNS, MAX_CHANGE_PAGE, MAX_DOC_BYTES, MAX_LABELS};
use noted_core::ops::{self, CardSlot, OpError};
use noted_core::{
    Change, DocPath, Expect, Hash, Index, Item, ItemId, PosKey, Store, StoreError, TodoState,
};
use std::{fs, path::Path};

const IDS: [&str; 8] = [
    "01M8RQKRF80000000000000001", // N1
    "01M8RQKSEG0000000000000002", // T1 ... T7
    "01M8RQKTDR0000000000000003",
    "01M8RQKVD00000000000000004",
    "01M8RQKWC80000000000000005",
    "01M8RQKXBG0000000000000006",
    "01M8RQKYAR0000000000000007",
    "01M8RQKZA00000000000000008",
];

fn id(i: usize) -> ItemId {
    IDS[i].parse().unwrap()
}

fn fixture(name: &str) -> (tempfile::TempDir, Store) {
    fn copy(source: &Path, dest: &Path) {
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let path = dest.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                fs::create_dir(&path).unwrap();
                copy(&entry.path(), &path);
            } else {
                fs::copy(entry.path(), path).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
        dir.path(),
    );
    let store = Store::open(dir.path()).unwrap();
    (dir, store)
}

struct Seen {
    index: Index,
    seq: u64,
    config: Hash,
}

impl Seen {
    fn new(store: &Store) -> Self {
        Self {
            seq: store.plan_head().unwrap(),
            index: Index::build(store).unwrap(),
            config: ops::load_config(store).unwrap().1,
        }
    }

    fn drop(
        &self,
        store: &Store,
        card: ItemId,
        column: Option<&str>,
        slot: CardSlot,
    ) -> Result<Change, OpError> {
        ops::move_card(
            store,
            &self.index,
            self.seq,
            &card,
            column,
            slot,
            Expect::Hash(self.index.get(&card).unwrap().hash),
            &self.config,
            "test",
        )
    }
}

fn item(s: &Store, id: ItemId) -> Item {
    ops::load_item(s, &id).unwrap().0
}
fn rank(s: &Store, id: ItemId) -> Option<PosKey> {
    item(s, id).todo.unwrap().rank
}
fn key(s: &str) -> Option<PosKey> {
    Some(s.parse().unwrap())
}
fn bytes(s: &Store, path: &DocPath) -> Vec<u8> {
    s.read(path).unwrap().map(|d| d.0).unwrap_or_default()
}

fn edit(s: &Store, card: ItemId, edit: impl FnOnce(&mut Item)) {
    let (mut item, hash) = ops::load_item(s, &card).unwrap();
    edit(&mut item);
    s.write(
        &DocPath::item(&card),
        &item.to_bytes(),
        Expect::Hash(hash),
        "setup",
    )
    .unwrap();
}

fn rejected<T: std::fmt::Debug>(s: &Store, op: impl FnOnce() -> Result<T, OpError>) -> OpError {
    let before = s.preview_snapshot().unwrap();
    let err = op().unwrap_err();
    assert_eq!(before, s.preview_snapshot().unwrap());
    err
}

fn assert_stale(s: &Store, err: OpError, expected: DocPath) {
    assert!(
        matches!(err, OpError::Store(StoreError::Stale {path, current}) if path == expected && current == s.read(&expected).unwrap().map(|d| d.1))
    );
}

fn writes(s: &Store, head: u64, mut paths: Vec<DocPath>) {
    let page = s.changes_since(head, MAX_CHANGE_PAGE).unwrap();
    assert!(!page.more);
    assert_eq!(page.seq - head, paths.len() as u64);
    let mut actual: Vec<_> = page.changes.into_iter().map(|c| c.path).collect();
    actual.sort();
    paths.sort();
    assert_eq!(actual, paths);
}

fn assert_labels(s: &Store, card: ItemId, old_log: &[u8], added: &[&str], removed: &[&str]) {
    let log = bytes(s, &DocPath::events(&card));
    let suffix = log.strip_prefix(old_log).unwrap();
    assert_eq!(suffix.iter().filter(|&&b| b == b'\n').count(), 1);
    let events = events::parse(suffix);
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].kind,
        EventKind::Labels {
            added: added.iter().map(|s| s.to_string()).collect(),
            removed: removed.iter().map(|s| s.to_string()).collect()
        }
    );
}

#[test]
fn drops_replace_all_column_labels_preserve_stages_and_log_only_set_changes() {
    let (_dir, s) = fixture("store-v12");
    let card = id(3);
    edit(&s, card, |i| i.tags.push("extra".into()));
    let old = item(&s, card);
    let log = bytes(&s, &DocPath::events(&card));
    let seen = Seen::new(&s);
    assert_eq!(
        seen.drop(&s, card, Some("todo"), CardSlot::End)
            .unwrap()
            .path,
        DocPath::item(&card)
    );
    writes(
        &s,
        seen.seq,
        vec![DocPath::item(&card), DocPath::events(&card)],
    );
    assert_labels(&s, card, &log, &["todo"], &["blocked", "doing"]);
    let mut new = item(&s, card);
    assert_eq!(new.tags, ["extra", "todo"]);
    new.todo.as_mut().unwrap().rank = old.todo.as_ref().unwrap().rank.clone();
    assert_eq!(new.todo, old.todo);
    for rank_value in [None, key("A000")] {
        let seen = Seen::new(&s);
        seen.drop(&s, card, Some("todo"), CardSlot::Rank(rank_value.clone()))
            .unwrap();
        assert_eq!(rank(&s, card), rank_value);
        writes(&s, seen.seq, vec![DocPath::item(&card)]);
    }
    let seen = Seen::new(&s);
    let log = bytes(&s, &DocPath::events(&card));
    seen.drop(&s, card, None, CardSlot::End).unwrap();
    assert_eq!(item(&s, card).tags, ["extra"]);
    writes(
        &s,
        seen.seq,
        vec![DocPath::item(&card), DocPath::events(&card)],
    );
    assert_labels(&s, card, &log, &[], &["todo"]);
}

#[test]
fn closed_cards_ignore_self_missing_and_impossible_slots_and_sort_by_updated() {
    let (_dir, s) = fixture("store-v12");
    let missing = ItemId::generate();
    edit(&s, id(1), |i| i.todo.as_mut().unwrap().rank = key("0"));
    for (n, slot, from) in [
        (6, CardSlot::Before(missing), "done"),
        (7, CardSlot::After(id(7)), "todo"),
    ] {
        let card = id(n);
        edit(&s, card, |i| {
            i.todo.as_mut().unwrap().rank = key("0000");
            i.updated = jiff::Timestamp::UNIX_EPOCH;
        });
        let old = item(&s, card);
        let log = bytes(&s, &DocPath::events(&card));
        let seen = Seen::new(&s);
        seen.drop(&s, card, Some("doing"), slot).unwrap();
        let moved = item(&s, card);
        assert_eq!(moved.todo, old.todo);
        assert!(moved.updated > old.updated);
        writes(
            &s,
            seen.seq,
            vec![DocPath::item(&card), DocPath::events(&card)],
        );
        assert_labels(&s, card, &log, &["doing"], &[from]);
        let seen = Seen::new(&s);
        seen.drop(&s, card, Some("done"), CardSlot::Rank(None))
            .unwrap();
        assert_eq!(rank(&s, card), key("0000"));
        edit(&s, card, |i| i.updated = old.updated);
    }
    edit(&s, id(6), |i| i.todo.as_mut().unwrap().rank = key("0"));
    let seen = Seen::new(&s);
    seen.drop(&s, id(5), Some("done"), CardSlot::Top).unwrap();
    assert_eq!(rank(&s, id(5)), key("U"));
    Seen::new(&s)
        .drop(&s, id(6), Some("done"), CardSlot::Before(id(6)))
        .unwrap();
    let board = Index::build(&s)
        .unwrap()
        .board(&s.config().unwrap().board.columns);
    assert_eq!(board.columns.last().unwrap().closed, [id(6), id(7)]);
}

#[test]
fn stale_card_anchor_or_marker_reports_live_hash_even_after_outgrowing_the_read_limit() {
    let oversized = vec![b'x'; MAX_DOC_BYTES as usize + 1];
    let hash = Hash::of(&oversized);
    let card = id(2);
    let anchor = id(1);
    for path in [
        DocPath::item(&card),
        DocPath::item(&anchor),
        DocPath::config(),
    ] {
        let (_dir, store) = fixture("store-v12");
        let seen = Seen::new(&store);
        fs::write(store.dir().join(path.as_str()), &oversized).unwrap();
        // An oversized marker prevents preview_snapshot from reading the store id.
        let snapshot = || (store.plan_head().unwrap(), store.list().unwrap());
        let before = snapshot();
        let error = seen
            .drop(&store, card, Some("doing"), CardSlot::Before(anchor))
            .unwrap_err();
        assert!(
            matches!(error, OpError::Store(StoreError::Stale {path: ref stale, current:Some(live)}) if stale == &path && live == hash),
            "{path}: {error}"
        );
        assert_eq!(snapshot(), before);
    }
}

#[test]
fn matching_or_unconditional_oversized_card_is_too_large_and_a_missing_shown_card_is_stale() {
    let (_dir, store) = fixture("store-v12");
    let seen = Seen::new(&store);
    let card = id(2);
    let path = DocPath::item(&card);
    let file = store.dir().join(path.as_str());
    let oversized = vec![b'x'; MAX_DOC_BYTES as usize + 1];
    fs::write(&file, &oversized).unwrap();
    for expect in [Expect::Hash(Hash::of(&oversized)), Expect::Any] {
        let error = rejected(&store, || {
            ops::move_card(
                &store,
                &seen.index,
                seen.seq,
                &card,
                None,
                CardSlot::End,
                expect,
                &seen.config,
                "test",
            )
        });
        assert!(matches!(
            error,
            OpError::Store(StoreError::TooLarge {
                limit: MAX_DOC_BYTES
            })
        ));
    }
    fs::remove_file(file).unwrap();
    assert_stale(
        &store,
        rejected(&store, || seen.drop(&store, card, None, CardSlot::End)),
        path,
    );
}

#[test]
fn intent_checks_config_first_then_card_and_refuses_open_self_anchor() {
    let (_dir, s) = fixture("store-v12");
    let seen = Seen::new(&s);
    for slot in [CardSlot::Before(id(1)), CardSlot::After(id(1))] {
        assert!(
            matches!(rejected(&s, || seen.drop(&s,id(1),Some("doing"),slot)), OpError::Invalid(p) if p[0].key == "rank")
        );
    }
    assert!(
        matches!(rejected(&s, || seen.drop(&s,id(0),None,CardSlot::Top)), OpError::NotATodo(i) if i == id(0))
    );
    assert!(
        matches!(rejected(&s, || seen.drop(&s,id(1),Some("hpc"),CardSlot::Top)), OpError::NotAColumn(c) if c == "hpc")
    );
    edit(&s, id(1), |i| i.body.push('x'));
    assert_stale(
        &s,
        rejected(&s, || seen.drop(&s, id(1), None, CardSlot::Top)),
        DocPath::item(&id(1)),
    );
    ops::set_columns(&s, &["other".into()], Expect::Hash(seen.config), "other").unwrap();
    assert_stale(
        &s,
        rejected(&s, || seen.drop(&s, id(1), Some("doing"), CardSlot::Top)),
        DocPath::config(),
    );
}

#[test]
fn anchor_that_moved_closed_or_disappeared_is_stale_at_its_current_hash() {
    for change in ["move", "close", "delete"] {
        let (_dir, s) = fixture("store-v12");
        let seen = Seen::new(&s);
        let a = id(1);
        match change {
            "move" => {
                seen.drop(&s, a, Some("todo"), CardSlot::End).unwrap();
            }
            "close" => edit(&s, a, |i| {
                i.todo.as_mut().unwrap().state = TodoState::Cancelled
            }),
            _ => {
                s.delete(&DocPath::item(&a), Expect::Any, "other").unwrap();
            }
        }
        assert_stale(
            &s,
            rejected(&s, || {
                seen.drop(&s, id(5), Some("doing"), CardSlot::Before(a))
            }),
            DocPath::item(&a),
        );
    }
}

#[test]
fn replan_uses_current_anchor_text_membership_and_both_gap_endpoints() {
    let (_dir, s) = fixture("store-v12");
    let seen = Seen::new(&s);
    // Text-only raw edit: no journal movement. The anchor/endpoint Check makes us replan.
    let mut a = item(&s, id(3));
    a.body.push('x');
    fs::write(s.dir().join(DocPath::item(&a.id).as_str()), a.to_bytes()).unwrap();
    seen.drop(&s, id(5), Some("doing"), CardSlot::Before(a.id))
        .unwrap();
    assert!(rank(&s, id(1)) < rank(&s, id(5)) && rank(&s, id(5)) < rank(&s, a.id));
    // A card arrived in the gap without changing either endpoint in the displayed index.
    seen.drop(&s, id(4), Some("doing"), CardSlot::Before(a.id))
        .unwrap();
    assert!(rank(&s, id(5)) < rank(&s, id(4)) && rank(&s, id(4)) < rank(&s, a.id));
    // T5 was absent from doing in the original index. Its initially stale anchor is now valid.
    seen.drop(&s, id(2), Some("doing"), CardSlot::After(id(5)))
        .unwrap();
    assert!(rank(&s, id(5)) < rank(&s, id(2)) && rank(&s, id(2)) < rank(&s, id(4)));
}

#[test]
fn impossible_displayed_gap_checks_its_endpoint_even_without_head_movement() {
    for oversized in [false, true] {
        let (_dir, store) = fixture("store-v12");
        let anchor = id(2);
        let card = id(5);
        edit(&store, anchor, |i| i.todo.as_mut().unwrap().rank = key("0"));
        let shown = Seen::new(&store);
        let path = DocPath::item(&anchor);
        let mut edited = item(&store, anchor);
        edited.todo.as_mut().unwrap().rank = key("U");
        let replacement = if oversized {
            vec![b'x'; MAX_DOC_BYTES as usize + 1]
        } else {
            edited.to_bytes()
        };
        fs::write(store.dir().join(path.as_str()), &replacement).unwrap();
        assert_eq!(store.plan_head().unwrap(), shown.seq);
        let drop = || shown.drop(&store, card, Some("todo"), CardSlot::Before(anchor));
        if oversized {
            let error = rejected(&store, drop);
            assert!(
                matches!(error,OpError::Store(StoreError::Stale{path:p,current:Some(h)}) if p==path && h==Hash::of(&replacement))
            );
        } else {
            let log = bytes(&store, &DocPath::events(&card));
            drop().unwrap();
            assert!(rank(&store, card).unwrap() < rank(&store, anchor).unwrap());
            assert_labels(&store, card, &log, &["todo"], &[]);
            writes(
                &store,
                shown.seq,
                vec![DocPath::item(&card), DocPath::events(&card)],
            );
        }
    }
}

#[test]
fn absent_unreadable_or_out_of_column_anchor_can_become_eligible_without_a_new_head() {
    for initial in ["absent", "unreadable", "another column"] {
        let (_dir, store) = fixture("store-v12");
        let anchor = id(2);
        let card = id(5);
        let path = DocPath::item(&anchor);
        let file = store.dir().join(path.as_str());
        let mut eligible = item(&store, anchor);
        eligible.todo.as_mut().unwrap().rank = key("U");
        match initial {
            "absent" => fs::remove_file(&file).unwrap(),
            "unreadable" => fs::write(&file, b"not an item").unwrap(),
            _ => {
                let mut moved = eligible.clone();
                moved.tags = vec!["doing".into()];
                fs::write(&file, moved.to_bytes()).unwrap();
            }
        }
        let shown = Seen::new(&store);
        let drop = || shown.drop(&store, card, Some("todo"), CardSlot::Before(anchor));
        assert_stale(&store, rejected(&store, drop), path);
        fs::write(&file, eligible.to_bytes()).unwrap();
        assert_eq!(store.plan_head().unwrap(), shown.seq);
        drop().unwrap();
        assert!(rank(&store, card).unwrap() < rank(&store, anchor).unwrap());
        writes(
            &store,
            shown.seq,
            vec![DocPath::item(&card), DocPath::events(&card)],
        );
    }
}

#[test]
fn minimum_key_refuses_until_old_impossible_gap_now_fits() {
    let (_dir, s) = fixture("store-v12");
    let a = id(2);
    let card = id(5);
    Seen::new(&s)
        .drop(&s, a, Some("todo"), CardSlot::Rank(key("0")))
        .unwrap();
    let old = Seen::new(&s);
    for slot in [CardSlot::Top, CardSlot::Before(a)] {
        assert!(
            matches!(rejected(&s, || old.drop(&s,card,Some("todo"),slot)), OpError::NoRank { before: None, after: Some(i) } if i == a)
        );
    }
    old.drop(&s, a, Some("todo"), CardSlot::End).unwrap();
    let head = s.plan_head().unwrap();
    old.drop(&s, card, Some("todo"), CardSlot::Top).unwrap();
    assert!(rank(&s, card) < rank(&s, a));
    writes(&s, head, vec![DocPath::item(&card), DocPath::events(&card)]);
}

#[test]
fn tied_and_adjacent_keys_use_ids_or_refuse_without_rebalancing() {
    for (left, right) in [("U", "U"), ("A", "A0")] {
        let (_dir, s) = fixture("store-v12");
        edit(&s, id(1), |i| i.todo.as_mut().unwrap().rank = key(left));
        edit(&s, id(3), |i| i.todo.as_mut().unwrap().rank = key(right));
        let seen = Seen::new(&s);
        if left == right {
            assert!(
                matches!(rejected(&s, || seen.drop(&s,id(5),Some("doing"),CardSlot::Before(id(3)))),OpError::NoRank {before: Some(l), after: Some(r)} if (l,r)==(id(1),id(3)))
            );
        }
        seen.drop(&s, id(2), Some("doing"), CardSlot::Before(id(3)))
            .unwrap();
        assert_eq!(rank(&s, id(2)), key(left));
        writes(
            &s,
            seen.seq,
            vec![DocPath::item(&id(2)), DocPath::events(&id(2))],
        );
    }
    // Reverse endpoint ids: the moving id fits neither A nor A0.
    let (_dir, s) = fixture("store-v12");
    edit(&s, id(3), |i| i.todo.as_mut().unwrap().rank = key("A"));
    edit(&s, id(1), |i| i.todo.as_mut().unwrap().rank = key("A0"));
    let seen = Seen::new(&s);
    assert!(
        matches!(rejected(&s, || seen.drop(&s,id(2),Some("doing"),CardSlot::After(id(3)))),OpError::NoRank {before: Some(l), after: Some(r)} if (l,r)==(id(3),id(1)))
    );
    seen.drop(&s, id(2), Some("doing"), CardSlot::Rank(key("A0")))
        .unwrap();
    let seen = Seen::new(&s);
    seen.drop(&s, id(1), Some("doing"), CardSlot::Before(id(2)))
        .unwrap();
    assert_eq!(rank(&s, id(1)), key("A0"));
}

#[test]
fn finite_prefix_gaps_use_the_least_successor_after_both_endpoint_ids_fail() {
    for (left, right, expected) in [(Some("A"), "A00", "A0"), (None, "00", "0")] {
        let (_dir, s) = fixture("store-v12");
        edit(&s, id(3), |i| {
            i.todo.as_mut().unwrap().rank = left.and_then(key)
        });
        edit(&s, id(1), |i| i.todo.as_mut().unwrap().rank = key(right));
        let seen = Seen::new(&s);
        let card = id(2);
        let log = bytes(&s, &DocPath::events(&card));
        seen.drop(&s, card, Some("doing"), CardSlot::Before(id(1)))
            .unwrap();
        assert_eq!(rank(&s, card), key(expected));
        writes(
            &s,
            seen.seq,
            vec![DocPath::item(&card), DocPath::events(&card)],
        );
        assert_labels(&s, card, &log, &["doing"], &["todo"]);
    }
}

#[test]
fn unranked_anchors_mean_after_last_ranked() {
    let (_dir, s) = fixture("store-v12");
    let a = id(2);
    Seen::new(&s)
        .drop(&s, a, Some("doing"), CardSlot::Rank(None))
        .unwrap();
    for (card, slot) in [(id(4), CardSlot::Before(a)), (id(5), CardSlot::After(a))] {
        let seen = Seen::new(&s);
        seen.drop(&s, card, Some("doing"), slot).unwrap();
        assert!(rank(&s, card) > rank(&s, id(3)));
    }
    assert!(rank(&s, id(5)) > rank(&s, id(4)));
    assert_eq!(rank(&s, a), None);
}

fn fill_to_doc_limit(item: &mut Item) {
    item.body = "\nx\n".into();
    let pad = MAX_DOC_BYTES as usize - item.to_bytes().len();
    item.body.insert_str(1, &"x".repeat(pad));
    assert_eq!(item.to_bytes().len(), MAX_DOC_BYTES as usize);
}

#[test]
fn finite_prefix_gap_that_exceeds_the_byte_budget_is_invalid_not_no_rank() {
    let (_dir, store) = fixture("store-v12");
    edit(&store, id(3), |i| i.todo.as_mut().unwrap().rank = key("A"));
    edit(&store, id(1), |i| {
        i.todo.as_mut().unwrap().rank = key("A00")
    });
    edit(&store, id(2), |i| {
        i.tags = vec!["doing".into()];
        i.todo.as_mut().unwrap().rank = key("U");
        fill_to_doc_limit(i);
    });
    let seen = Seen::new(&store);
    let error = rejected(&store, || {
        seen.drop(&store, id(2), Some("doing"), CardSlot::Before(id(1)))
    });
    assert!(matches!(error, OpError::Invalid(p) if p[0].key == "rank"));
    let mut right = item(&store, id(1));
    right.todo.as_mut().unwrap().rank = key("D");
    fs::write(
        store.dir().join(DocPath::item(&id(1)).as_str()),
        right.to_bytes(),
    )
    .unwrap();
    assert_eq!(store.plan_head().unwrap(), seen.seq);
    seen.drop(&store, id(2), Some("doing"), CardSlot::Before(id(1)))
        .unwrap();
    assert_eq!(rank(&store, id(2)), key("B"));
    writes(&store, seen.seq, vec![DocPath::item(&id(2))]);
}

#[test]
fn rank_key_budget_uses_short_fitting_key_else_invalid() {
    for n in [2, 5] {
        let (_dir, s) = fixture("store-v12");
        edit(&s, id(3), |i| i.todo.as_mut().unwrap().rank = key("z"));
        let card = id(n);
        edit(&s, card, |i| {
            i.tags = vec!["doing".into()];
            i.todo.as_mut().unwrap().rank = key("A");
            fill_to_doc_limit(i);
        });
        let seen = Seen::new(&s);
        if card > id(3) {
            seen.drop(&s, card, Some("doing"), CardSlot::End).unwrap();
            assert_eq!(rank(&s, card), key("z"));
            writes(&s, seen.seq, vec![DocPath::item(&card)]);
        } else {
            assert!(
                matches!(rejected(&s, || seen.drop(&s,card,Some("doing"),CardSlot::End)), OpError::Invalid(p) if p[0].key == "rank")
            );
        }
    }
}

#[test]
fn moving_schema_two_content_promotes_marker_check_once_with_original_bytes() {
    let (_dir, s) = fixture("store-basic");
    let card: ItemId = "01M9FFQXW3BXVFA0N05TY65W3N".parse().unwrap();
    let marker = DocPath::config();
    let path = DocPath::item(&card);
    let raw = format!(
        "# retained marker spelling\n{}",
        String::from_utf8(bytes(&s, &marker)).unwrap()
    );
    fs::write(s.dir().join(marker.as_str()), &raw).unwrap();
    let mut old = item(&s, card);
    old.todo.as_mut().unwrap().stages[0]
        .needs
        .push("absent".into());
    fs::write(s.dir().join(path.as_str()), old.to_bytes()).unwrap();
    s.reconcile().unwrap();
    let seen = Seen::new(&s);
    seen.drop(&s, card, None, CardSlot::Rank(key("A"))).unwrap();
    writes(&s, seen.seq, vec![path.clone(), marker.clone()]);
    assert_eq!(
        bytes(&s, &marker),
        raw.replacen("schema = 1", "schema = 2", 1).as_bytes()
    );
    old.updated = item(&s, card).updated;
    old.todo.as_mut().unwrap().rank = key("A");
    assert_eq!(bytes(&s, &path), old.to_bytes());
    let seen = Seen::new(&s);
    seen.drop(&s, card, None, CardSlot::Rank(None)).unwrap();
    writes(&s, seen.seq, vec![path]);
}

#[test]
fn set_columns_checks_names_count_uniqueness_and_shown_hash() {
    let (_dir, s) = fixture("store-basic");
    let seen = Seen::new(&s);
    let mut max: Vec<_> = (0..MAX_BOARD_COLUMNS).map(|n| format!("c{n}")).collect();
    ops::set_columns(&s, &max, Expect::Hash(seen.config), "test").unwrap();
    writes(&s, seen.seq, vec![DocPath::config()]);
    let (cfg, h) = ops::load_config(&s).unwrap();
    assert_eq!(cfg.schema, 2);
    assert_eq!(cfg.board.columns, max);
    assert!(cfg.labels.is_empty());
    assert_stale(
        &s,
        rejected(&s, || {
            ops::set_columns(&s, &[], Expect::Hash(seen.config), "test")
        }),
        DocPath::config(),
    );
    max.push("extra".into());
    for cols in [max, vec!["ok".into(), "ok".into()], vec!["Bad".into()]] {
        assert!(matches!(
            rejected(&s, || ops::set_columns(&s, &cols, Expect::Hash(h), "test")),
            OpError::Invalid(_)
        ));
    }
}

#[test]
fn identical_bounded_columns_return_the_existing_change_with_excess_label_definitions() {
    let (_dir, store) = fixture("store-v12");
    let path = DocPath::config();
    let (mut cfg, _) = ops::load_config(&store).unwrap();
    cfg.labels = (0..=MAX_LABELS)
        .map(|i| (format!("label{i}"), Default::default()))
        .collect();
    cfg.board.columns = (0..MAX_BOARD_COLUMNS).map(|i| format!("c{i}")).collect();
    let canonical = cfg.to_bytes();
    fs::write(store.dir().join(path.as_str()), &canonical).unwrap();
    let existing = store
        .reconcile()
        .unwrap()
        .into_iter()
        .find(|c| c.path == path)
        .unwrap();
    let (shown, hash) = ops::load_config(&store).unwrap();
    assert_eq!(shown, cfg);
    assert_eq!(shown.schema, 2);
    assert_eq!(existing.hash, Some(hash));
    let journal = store.state_dir().join("changes.jsonl");
    let before = store.preview_snapshot().unwrap();
    let prior_journal = fs::read(&journal).unwrap();

    let mut reordered = shown.board.columns.clone();
    reordered.swap(0, 1);
    let err = ops::set_columns(&store, &reordered, Expect::Hash(hash), "test").unwrap_err();
    assert!(matches!(err, OpError::Invalid(p) if p.iter().any(|p| p.key == "labels")));
    assert_eq!(store.preview_snapshot().unwrap(), before);
    assert_eq!(fs::read(&journal).unwrap(), prior_journal);

    let change =
        ops::set_columns(&store, &shown.board.columns, Expect::Hash(hash), "test").unwrap();
    assert_eq!(change, existing);
    assert_eq!(bytes(&store, &path), canonical);
    assert_eq!(store.preview_snapshot().unwrap(), before);
    assert_eq!(fs::read(&journal).unwrap(), prior_journal);
}

#[test]
fn count_limits_apply_to_the_result_of_marker_writes_but_not_checks() {
    let (_dir, s) = fixture("store-v12");
    let path = DocPath::config();
    let (mut cfg, _) = ops::load_config(&s).unwrap();
    cfg.labels = (0..MAX_LABELS + 2)
        .map(|i| (format!("l{i}"), Default::default()))
        .collect();
    cfg.board.columns = (0..MAX_BOARD_COLUMNS + 2)
        .map(|i| format!("c{i}"))
        .collect();
    let marker = s.dir().join(path.as_str());
    fs::write(&marker, cfg.to_bytes()).unwrap();
    let h = ops::load_config(&s).unwrap().1;
    let before = s.preview_snapshot().unwrap();
    assert!(ops::board_init(&s, &h, "test").unwrap().is_empty());
    assert_eq!(s.preview_snapshot().unwrap(), before);
    let small = vec!["small".into()];
    assert!(
        matches!(rejected(&s,|| ops::set_columns(&s,&small,Expect::Hash(h),"test")), OpError::Invalid(p) if p[0].key == "labels")
    );
    cfg.labels.clear();
    fs::write(&marker, cfg.to_bytes()).unwrap();
    s.reconcile().unwrap();
    let seen = Seen::new(&s);
    ops::set_columns(&s, &small, Expect::Hash(seen.config), "test").unwrap();
    writes(&s, seen.seq, vec![path]);
    assert_eq!(s.config().unwrap().board.columns, small);
}

#[test]
fn raising_an_over_limit_checked_marker_is_an_atomic_refusal() {
    let (_dir, s) = fixture("store-v12");
    let path = DocPath::config();
    let (mut cfg, _) = ops::load_config(&s).unwrap();
    cfg.schema = 1;
    cfg.board.columns = vec!["todo".into()];
    cfg.labels = (0..=MAX_LABELS)
        .map(|i| (format!("l{i}"), Default::default()))
        .collect();
    fs::write(s.dir().join(path.as_str()), cfg.to_bytes()).unwrap();
    let seen = Seen::new(&s);
    let err = rejected(&s, || seen.drop(&s, id(1), None, CardSlot::Top));
    assert!(matches!(err,OpError::Invalid(p) if p[0].key == "labels"));
    let mut unplaced = item(&s, id(5));
    unplaced.todo.as_mut().unwrap().stages[0]
        .needs
        .push("absent".into());
    fs::write(
        s.dir().join(DocPath::item(&id(5)).as_str()),
        unplaced.to_bytes(),
    )
    .unwrap();
    let err = rejected(&s, || ops::board_init(&s, &seen.config, "test"));
    assert!(matches!(err,OpError::Invalid(p) if p[0].key == "labels"));
    assert_eq!(s.config().unwrap().schema, 1);
}

#[test]
fn board_init_places_legacy_cards_in_tree_order_with_one_event_and_is_idempotent() {
    let (_dir, s) = fixture("store-basic");
    let seen = Seen::new(&s);
    assert_eq!(s.config().unwrap().schema, 1);
    let expected = [
        ("01M9SY6DNV", "doing"),
        ("01M9DEGG4Q", "blocked"),
        ("01M7Q2QA2T", "done"),
        ("01M8S1XAQ5", "doing"),
        ("01M9FFQXW3", "todo"),
    ];
    let mut paths = vec![DocPath::config()];
    let mut logs = vec![];
    for (prefix, column) in expected {
        let card = seen.index.resolve(prefix).unwrap();
        paths.extend([DocPath::item(&card), DocPath::events(&card)]);
        logs.push((card, column, bytes(&s, &DocPath::events(&card))));
    }
    let changes = ops::board_init(&s, &seen.config, "test").unwrap();
    writes(&s, seen.seq, paths.clone());
    let mut returned: Vec<_> = changes.into_iter().map(|c| c.path).collect();
    paths.sort();
    returned.sort();
    assert_eq!(paths, returned);
    let (cfg, h) = ops::load_config(&s).unwrap();
    assert_eq!(cfg.schema, 2);
    let done = seen.index.resolve("01M7Q2QA2T").unwrap();
    let cancelled = seen.index.resolve("01M8XTP8BS").unwrap();
    let board = Index::build(&s).unwrap().board(&cfg.board.columns);
    assert_eq!(board.columns[0].label, None);
    assert_eq!(board.columns[0].closed, [cancelled]);
    assert_eq!(board.columns.last().unwrap().label.as_deref(), Some("done"));
    assert_eq!(board.columns.last().unwrap().closed, [done]);
    assert_eq!(
        item(&s, done).todo.unwrap().derived_state(),
        TodoState::Done
    );
    assert_eq!(
        item(&s, cancelled).todo.unwrap().derived_state(),
        TodoState::Cancelled
    );
    let tables = "[board]\ncolumns = [\"todo\", \"doing\", \"blocked\", \"done\"]\n\n[labels.blocked]\ncolor = \"#d73a4a\"\ndescription = \"Waits for something outside\"\n\n[labels.doing]\ncolor = \"#fbca04\"\ndescription = \"In progress\"\n\n[labels.done]\ncolor = \"#0e8a16\"\ndescription = \"Finished\"\n\n[labels.todo]\ncolor = \"#c5def5\"\ndescription = \"Not started\"\n";
    assert!(
        String::from_utf8(bytes(&s, &DocPath::config()))
            .unwrap()
            .ends_with(tables)
    );
    let mut tails = std::collections::BTreeMap::new();
    for (card, column, old_log) in logs {
        assert_labels(&s, card, &old_log, &[column], &[]);
        assert!(item(&s, card).tags.contains(&column.to_owned()));
        let r = rank(&s, card).unwrap();
        assert!(tails.insert(column, r.clone()).is_none_or(|prev| prev < r));
    }
    assert_stale(
        &s,
        rejected(&s, || ops::board_init(&s, &seen.config, "test")),
        DocPath::config(),
    );
    let before = s.preview_snapshot().unwrap();
    assert!(ops::board_init(&s, &h, "test").unwrap().is_empty());
    assert_eq!(before, s.preview_snapshot().unwrap());
}

#[test]
fn board_init_places_readable_rows_including_lost_descendants_and_skips_wrong_file_ids() {
    let (_dir, store) = fixture("store-damaged");
    let seen = Seen::new(&store);
    let doing = seen.index.resolve("01M892BPMG").unwrap();
    let lost = seen.index.resolve("01M7YTFRPJ").unwrap();
    let done = seen.index.resolve("01M88YXV21").unwrap();
    let todo = seen.index.resolve("01M7W4N5KC").unwrap();
    let mut impostor = item(&store, doing);
    impostor.todo.as_mut().unwrap().state = TodoState::Cancelled;
    let other = DocPath::item(&ItemId::generate());
    fs::write(store.dir().join(other.as_str()), impostor.to_bytes()).unwrap();
    store.reconcile().unwrap();
    let head = store.plan_head().unwrap();
    ops::board_init(&store, &seen.config, "test").unwrap();
    let mut expected = vec![DocPath::config()];
    for (id, col) in [
        (todo, "todo"),
        (done, "done"),
        (doing, "doing"),
        (lost, "doing"),
    ] {
        assert!(item(&store, id).tags.iter().any(|tag| tag == col));
        expected.extend([DocPath::item(&id), DocPath::events(&id)]);
    }
    writes(&store, head, expected);
    assert_eq!(rank(&store, doing), key("U"));
    assert!(rank(&store, lost) > rank(&store, doing));
}

#[test]
fn board_init_respects_existing_columns_definitions_and_closed_tail() {
    let (_dir, s) = fixture("store-v12");
    edit(&s, id(7), |i| i.todo.as_mut().unwrap().rank = key("z"));
    let seen = Seen::new(&s);
    ops::board_init(&s, &seen.config, "test").unwrap();
    writes(
        &s,
        seen.seq,
        vec![DocPath::item(&id(5)), DocPath::events(&id(5))],
    );
    assert_eq!(item(&s, id(5)).tags, ["todo"]);
    assert!(rank(&s, id(5)) > key("z"));
    let (mut cfg, hash) = ops::load_config(&s).unwrap();
    cfg.board.columns.clear();
    cfg.labels.get_mut("todo").unwrap().description = Some("custom".into());
    s.write(
        &DocPath::config(),
        &cfg.to_bytes(),
        Expect::Hash(hash),
        "setup",
    )
    .unwrap();
    let seen = Seen::new(&s);
    ops::board_init(&s, &seen.config, "test").unwrap();
    writes(&s, seen.seq, vec![DocPath::config()]);
    assert_eq!(s.config().unwrap().labels, cfg.labels);
}
