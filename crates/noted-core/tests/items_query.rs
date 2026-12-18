//! The Items query (`Index::items`, DESIGN.md §5.4 "index/items.rs (v1.3)" and §11 "Changed
//! (v1.3)", case "Pure query"): the presets against `Index::todos` and `Index::search`, the tree
//! rows, the five sorts, the dates, the limit, the two codecs, and that nothing is written.

use jiff::civil::{Date, date};
use noted_core::{
    DueFilter, Index, ItemFilter, ItemId, ItemRow, ItemRows, ItemSort, ItemState, Kind, Preset,
    Store, TodoFilter, TodoSort, TodoView,
    limits::MAX_ITEM_ROWS,
    ops::{self, NewItem},
};
use proptest::prelude::*;
use std::collections::{BTreeMap, HashSet};
use std::{fs, path::Path, path::PathBuf};

const TODAY: Date = date(2026, 12, 18);

fn copy_tree(src: &Path, dst: &Path) {
    for entry in fs::read_dir(src).unwrap() {
        let e = entry.unwrap();
        let dest = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            fs::create_dir(&dest).unwrap();
            copy_tree(&e.path(), &dest);
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}

/// A copy of a fixture store in a temporary directory, before it is opened.
fn copy(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
        dir.path(),
    );
    dir
}

fn open(dir: &tempfile::TempDir) -> (Store, Index) {
    let store = Store::open(dir.path()).unwrap();
    let index = Index::build(&store).unwrap();
    (store, index)
}

fn fixture(name: &str) -> (tempfile::TempDir, Store, Index) {
    let dir = copy(name);
    let (store, index) = open(&dir);
    (dir, store, index)
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.extend(files(&path));
        } else {
            all.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    all
}

fn ids(rows: &[ItemRow]) -> Vec<ItemId> {
    rows.iter().map(|r| r.id).collect()
}

fn matched_ids(rows: &ItemRows) -> Vec<ItemId> {
    rows.rows
        .iter()
        .filter(|r| r.matched)
        .map(|r| r.id)
        .collect()
}

fn items(index: &Index, filter: &ItemFilter) -> ItemRows {
    index.items(filter, TODAY, usize::MAX)
}

fn id_of(index: &Index, prefix: &str) -> ItemId {
    index.resolve(prefix).unwrap()
}

/// One line per row: depth as indentation, `*` for a match, `v` for an open row, `!` for lost.
fn render(index: &Index, rows: &ItemRows) -> Vec<String> {
    rows.rows
        .iter()
        .map(|r| {
            format!(
                "{}{}{}{}{} {}",
                "  ".repeat(r.depth),
                if r.matched { '*' } else { '-' },
                if r.open { 'v' } else { '.' },
                if r.has_children { '+' } else { '.' },
                if r.lost { '!' } else { ' ' },
                index.get(&r.id).unwrap().title
            )
        })
        .collect()
}

fn state_of(view: TodoView) -> ItemState {
    match view {
        TodoView::Active => ItemState::Active,
        TodoView::Blocked => ItemState::Blocked,
        TodoView::Open => ItemState::Open,
        TodoView::Done => ItemState::Done,
        TodoView::Cancelled => ItemState::Cancelled,
        TodoView::All => ItemState::All,
    }
}

const VIEWS: [TodoView; 6] = [
    TodoView::Active,
    TodoView::Blocked,
    TodoView::Open,
    TodoView::Done,
    TodoView::Cancelled,
    TodoView::All,
];

#[test]
fn presets_reproduce_every_todo_view_and_sort() {
    for name in ["store-v12", "store-basic", "store-damaged"] {
        let (_dir, _store, index) = fixture(name);
        let mut tags: Vec<Option<String>> = vec![None];
        let mut workflows: Vec<Option<String>> = vec![None];
        for entry in index.entries() {
            tags.extend(entry.tags.iter().cloned().map(Some));
            if let Some(w) = entry.todo.as_ref().and_then(|t| t.workflow.clone()) {
                workflows.push(Some(w));
            }
        }
        tags.sort();
        tags.dedup();
        workflows.sort();
        workflows.dedup();
        let mut checked = 0;
        for view in VIEWS {
            for (sort, item_sort) in [
                (TodoSort::Due, ItemSort::Due),
                (TodoSort::Updated, ItemSort::Updated),
                (TodoSort::Tree, ItemSort::Tree),
            ] {
                for tag in &tags {
                    for workflow in &workflows {
                        let expected = index.todos(&TodoFilter {
                            view,
                            tag: tag.clone(),
                            workflow: workflow.clone(),
                            text: None,
                            sort,
                        });
                        let filter = ItemFilter {
                            kind: Some(Kind::Todo),
                            state: state_of(view),
                            labels: tag.iter().cloned().collect(),
                            workflow: workflow.clone(),
                            sort: item_sort,
                            ..ItemFilter::default()
                        };
                        let got = items(&index, &filter);
                        assert_eq!(
                            matched_ids(&got),
                            expected,
                            "{name}: {view:?} {sort:?} {tag:?} {workflow:?}"
                        );
                        assert_eq!(got.matches, expected.len());
                        if item_sort != ItemSort::Tree {
                            assert_eq!(ids(&got.rows), expected);
                            assert!(got.rows.iter().all(|r| r.depth == 0 && r.matched));
                        }
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked >= 18, "{name}: {checked}");
    }
}

#[test]
fn presets_are_the_filters_of_the_old_views() {
    let open = ItemFilter::preset(Preset::OpenTodos);
    assert_eq!(
        (open.kind, open.state, open.sort, open.due),
        (
            Some(Kind::Todo),
            ItemState::Open,
            ItemSort::Due,
            DueFilter::Any
        )
    );
    let overdue = ItemFilter::preset(Preset::Overdue);
    assert_eq!(
        (overdue.kind, overdue.state, overdue.sort, overdue.due),
        (
            Some(Kind::Todo),
            ItemState::All,
            ItemSort::Due,
            DueFilter::Overdue
        )
    );
    assert_eq!(
        ItemFilter::preset(Preset::Blocked).state,
        ItemState::Blocked
    );
    assert_eq!(ItemFilter::preset(Preset::Done).state, ItemState::Done);
    assert_eq!(ItemFilter::preset(Preset::All), ItemFilter::default());
    assert!(ItemFilter::preset(Preset::All).is_default());
    for preset in [
        Preset::OpenTodos,
        Preset::Blocked,
        Preset::Overdue,
        Preset::Done,
    ] {
        assert!(!ItemFilter::preset(preset).is_default());
    }
    assert!(
        !ItemFilter {
            sort: ItemSort::Tree,
            root: Some(ItemId::from_parts(1, 1)),
            ..ItemFilter::default()
        }
        .is_default()
    );
    assert!(
        !ItemFilter {
            sort: ItemSort::Best,
            ..ItemFilter::default()
        }
        .is_default()
    );
}

#[test]
fn best_reproduces_the_order_of_search() {
    for name in ["store-v12", "store-basic"] {
        let (_dir, _store, index) = fixture(name);
        let mut seen_hits = 0;
        for text in [
            "slurm", "SLURM", "hpc", "onboard", "new user", "sacctmgr", "order", "o", "zzzzqq",
            "login",
        ] {
            let expected: Vec<ItemId> = index
                .search(text, usize::MAX)
                .into_iter()
                .map(|h| h.id)
                .collect();
            seen_hits += expected.len();
            let filter = ItemFilter {
                text: Some(text.into()),
                sort: ItemSort::Best,
                ..ItemFilter::default()
            };
            let got = items(&index, &filter);
            assert_eq!(ids(&got.rows), expected, "{name}: {text}");
            assert_eq!(got.matches, expected.len());
            assert!(
                got.rows
                    .iter()
                    .all(|r| r.depth == 0 && r.matched && !r.open)
            );

            let todos_only = ItemFilter {
                kind: Some(Kind::Todo),
                ..filter
            };
            let expected: Vec<ItemId> = expected
                .into_iter()
                .filter(|id| index.get(id).unwrap().kind == Kind::Todo)
                .collect();
            assert_eq!(ids(&items(&index, &todos_only).rows), expected);
        }
        assert!(seen_hits > 10);
    }
}

#[test]
fn a_text_in_a_todo_filter_matches_fuzzily_not_as_a_substring() {
    let (_dir, _store, index) = fixture("store-v12");
    let old = index.todos(&TodoFilter {
        view: TodoView::All,
        text: Some("opr".into()),
        ..TodoFilter::default()
    });
    assert!(old.is_empty());
    let new = items(
        &index,
        &ItemFilter {
            text: Some("opr".into()),
            kind: Some(Kind::Todo),
            sort: ItemSort::Best,
            ..ItemFilter::default()
        },
    );
    assert!(!new.rows.is_empty());
    assert!(
        new.rows
            .iter()
            .any(|r| index.get(&r.id).unwrap().title.contains("Hopper"))
    );
    // Whatever the substring rule finds, the fuzzy rule finds too.
    for text in ["user", "order", "the", "hopper"] {
        let old = index.todos(&TodoFilter {
            view: TodoView::All,
            text: Some(text.into()),
            sort: TodoSort::Tree,
            ..TodoFilter::default()
        });
        let new: HashSet<_> = matched_ids(&items(
            &index,
            &ItemFilter {
                text: Some(text.into()),
                kind: Some(Kind::Todo),
                ..ItemFilter::default()
            },
        ))
        .into_iter()
        .collect();
        assert!(old.iter().all(|id| new.contains(id)), "{text}");
    }
}

#[test]
fn no_filter_gives_every_item_in_tree_order() {
    let (_dir, _store, index) = fixture("store-basic");
    let got = items(&index, &ItemFilter::default());
    assert_eq!((got.matches, got.total, got.truncated), (12, 12, false));
    let expected = [
        "Cluster operations",
        "  Onboarding",
        "    Onboard new user: A. Lovelace",
        "      Project code request",
        "    Onboard new user: G. Hopper",
        "    Onboard new user: K. Johnson",
        "  Maintenance window in January",
        "    Order a replacement PSU",
        "Reading list",
        "  Slurm account policy",
        "  Storage quota – notes",
        "Read the \"Slurm accounting\" chapter",
    ];
    let titles: Vec<String> = got
        .rows
        .iter()
        .map(|r| {
            format!(
                "{}{}",
                "  ".repeat(r.depth),
                index.get(&r.id).unwrap().title
            )
        })
        .collect();
    assert_eq!(titles, expected);
    // Without a condition nothing is forced open and every row is a match.
    assert!(got.rows.iter().all(|r| r.matched && !r.open && !r.lost));
    let cluster = &got.rows[0];
    assert!(cluster.has_children);
    assert!(!got.rows[3].has_children);
    // `root` and the `Best` sort with no text change nothing about the folds.
    let rooted = items(
        &index,
        &ItemFilter {
            root: Some(id_of(&index, "01M6DPMPN2")),
            ..ItemFilter::default()
        },
    );
    assert_eq!(rooted.rows.len(), 5);
    assert_eq!(rooted.rows[0].depth, 0);
    assert!(rooted.rows.iter().all(|r| r.matched && !r.open));
    assert_eq!(rooted.total, 12);
    let best = items(
        &index,
        &ItemFilter {
            sort: ItemSort::Best,
            ..ItemFilter::default()
        },
    );
    assert_eq!(best, got);
}

#[test]
fn a_match_below_a_collapsed_branch_comes_with_its_ancestors() {
    let (_dir, _store, index) = fixture("store-basic");
    let filter = ItemFilter {
        text: Some("project code request".into()),
        ..ItemFilter::default()
    };
    let got = items(&index, &filter);
    assert_eq!(
        render(&index, &got),
        [
            "-v+  Cluster operations",
            "  -v+  Onboarding",
            "    -v+  Onboard new user: A. Lovelace",
            "      *..  Project code request",
        ]
    );
    // The ancestors are unmatched but never counted as matches.
    assert_eq!((got.matches, got.total), (1, 12));
    assert_eq!(
        got.rows.iter().map(|r| r.depth).collect::<Vec<_>>(),
        [0, 1, 2, 3]
    );

    // A match that has a match below it is a match and open.
    let both = items(
        &index,
        &ItemFilter {
            labels: vec!["hpc".into()],
            ..ItemFilter::default()
        },
    );
    let row = |prefix: &str| {
        let id = id_of(&index, prefix);
        both.rows.iter().find(|r| r.id == id).unwrap()
    };
    // Lovelace has the label and holds no match: a match, not open. Its ancestors are open.
    let lovelace = row("01M9SY6DNV");
    assert!(lovelace.matched && !lovelace.open && lovelace.has_children);
    assert!(row("01M6DN6WYE").open);
    // A row for an item that matches and holds a match is both.
    let both_ways = items(
        &index,
        &ItemFilter {
            kind: Some(Kind::Todo),
            ..ItemFilter::default()
        },
    );
    assert!(both_ways.rows.iter().all(|r| r.matched || r.open));

    // Nothing matches: no row, but the counts are still there.
    let none = items(
        &index,
        &ItemFilter {
            text: Some("zzzzqq".into()),
            ..ItemFilter::default()
        },
    );
    assert_eq!(
        (none.rows.len(), none.matches, none.total, none.truncated),
        (0, 0, 12, false)
    );
}

#[test]
fn ancestors_stop_at_the_root() {
    let (_dir, _store, index) = fixture("store-basic");
    let onboarding = id_of(&index, "01M6DPMPN2");
    let filter = ItemFilter {
        text: Some("project code request".into()),
        root: Some(onboarding),
        ..ItemFilter::default()
    };
    let got = items(&index, &filter);
    assert_eq!(
        render(&index, &got),
        [
            "-v+  Onboarding",
            "  -v+  Onboard new user: A. Lovelace",
            "    *..  Project code request",
        ]
    );
    // A root that holds no match gives no row; so does a root that names no item.
    let outside = ItemFilter {
        root: Some(id_of(&index, "01M6PD0RJ7")),
        ..filter.clone()
    };
    assert!(items(&index, &outside).rows.is_empty());
    let unknown = ItemFilter {
        root: Some(ItemId::from_parts(5, 5)),
        ..ItemFilter::default()
    };
    let got = items(&index, &unknown);
    assert_eq!(
        (got.rows.len(), got.matches, got.total, got.truncated),
        (0, 0, 12, false)
    );
    // The root is itself a match when it passes.
    let root_matches = ItemFilter {
        kind: Some(Kind::Note),
        root: Some(onboarding),
        ..ItemFilter::default()
    };
    let got = items(&index, &root_matches);
    assert_eq!(got.rows[0].id, onboarding);
    assert!(got.rows[0].matched);
    // Flat sorts honour the root too.
    let flat = ItemFilter {
        sort: ItemSort::Title,
        root: Some(onboarding),
        ..ItemFilter::default()
    };
    assert_eq!(items(&index, &flat).rows.len(), 5);
}

#[test]
fn labels_must_all_be_on_the_item() {
    let (_dir, _store, index) = fixture("store-basic");
    let with = |labels: &[&str]| {
        matched_ids(&items(
            &index,
            &ItemFilter {
                labels: labels.iter().map(|s| s.to_string()).collect(),
                sort: ItemSort::Title,
                ..ItemFilter::default()
            },
        ))
    };
    assert_eq!(with(&["hpc"]).len(), 4);
    assert_eq!(with(&["onboarding"]).len(), 4);
    assert_eq!(with(&["hpc", "maintenance"]).len(), 1);
    assert_eq!(with(&["hpc", "storage"]).len(), 0);
    assert_eq!(with(&["nonesuch"]).len(), 0);
    // Every label must be on the item: the same as the intersection of the single ones.
    let both = with(&["hpc", "onboarding"]);
    let hpc = with(&["hpc"]);
    let onboarding = with(&["onboarding"]);
    let expected: Vec<ItemId> = hpc
        .into_iter()
        .filter(|id| onboarding.contains(id))
        .collect();
    assert_eq!(both, expected);
    assert!(!both.is_empty() && both.len() < 4);
}

#[test]
fn states_leave_out_notes_and_follow_the_derived_state() {
    let (_dir, _store, index) = fixture("store-basic");
    let count = |state, kind| {
        items(
            &index,
            &ItemFilter {
                state,
                kind,
                sort: ItemSort::Title,
                ..ItemFilter::default()
            },
        )
        .matches
    };
    assert_eq!(count(ItemState::All, None), 12);
    assert_eq!(count(ItemState::All, Some(Kind::Note)), 6);
    assert_eq!(count(ItemState::Open, None), 4);
    assert_eq!(count(ItemState::Active, None), 2);
    assert_eq!(count(ItemState::Blocked, None), 1);
    assert_eq!(count(ItemState::Done, None), 1);
    assert_eq!(count(ItemState::Cancelled, None), 1);
    for state in [
        ItemState::Open,
        ItemState::Active,
        ItemState::Blocked,
        ItemState::Done,
        ItemState::Cancelled,
    ] {
        assert_eq!(count(state, Some(Kind::Note)), 0, "{state:?}");
    }
    // The stale stored state of the damaged fixture is not what counts.
    let (_dir, _store, damaged) = fixture("store-damaged");
    let done = items(
        &damaged,
        &ItemFilter {
            state: ItemState::Done,
            ..ItemFilter::default()
        },
    );
    let done_ids = matched_ids(&done);
    assert!(done_ids.contains(&id_of(&damaged, "01M88YXV21")));
    assert!(!done_ids.contains(&id_of(&damaged, "01M892BPMG")));
    let todos = damaged.todos(&TodoFilter {
        view: TodoView::Done,
        sort: TodoSort::Tree,
        ..TodoFilter::default()
    });
    assert_eq!(done_ids, todos);
}

#[test]
fn a_lost_item_is_a_root_row_after_the_others() {
    let dir = copy("store-basic");
    // Remove the parent of two subtrees (D21): their roots are lost.
    fs::remove_file(dir.path().join("items/01M6DN6WYECRE402J5P3RY7C9J.md")).unwrap();
    let (_store, index) = open(&dir);
    assert_eq!(index.lost().len(), 2);
    let got = items(&index, &ItemFilter::default());
    assert_eq!(got.total, 11);
    assert_eq!(
        render(&index, &got),
        [
            "*.+  Reading list",
            "  *..  Slurm account policy",
            "  *..  Storage quota – notes",
            "*..  Read the \"Slurm accounting\" chapter",
            "*.+! Onboarding",
            "  *.+! Onboard new user: A. Lovelace",
            "    *..! Project code request",
            "  *..! Onboard new user: G. Hopper",
            "  *..! Onboard new user: K. Johnson",
            "*.+! Maintenance window in January",
            "  *..! Order a replacement PSU",
        ]
    );
    // A match below a lost item comes with it, flagged lost, after the others.
    let filter = ItemFilter {
        text: Some("project code request".into()),
        ..ItemFilter::default()
    };
    let got = items(&index, &filter);
    assert_eq!(
        render(&index, &got),
        [
            "-v+! Onboarding",
            "  -v+! Onboard new user: A. Lovelace",
            "    *..! Project code request",
        ]
    );
    // `root` at a lost item or below it keeps the flag.
    for prefix in ["01M6DPMPN2", "01M9SY6DNV"] {
        let got = items(
            &index,
            &ItemFilter {
                root: Some(id_of(&index, prefix)),
                ..ItemFilter::default()
            },
        );
        assert!(got.rows.iter().all(|r| r.lost), "{prefix}");
    }
    // Flat lists flag them too.
    let flat = items(
        &index,
        &ItemFilter {
            sort: ItemSort::Title,
            ..ItemFilter::default()
        },
    );
    let lost: HashSet<_> = index
        .entries()
        .iter()
        .filter(|e| {
            let top = index.ancestors(&e.id).first().copied().unwrap_or(e.id);
            index.lost().contains(&top)
        })
        .map(|e| e.id)
        .collect();
    assert_eq!(lost.len(), 7);
    for row in &flat.rows {
        assert_eq!(row.lost, lost.contains(&row.id));
    }
}

#[test]
fn the_damaged_store_has_lost_rows_and_no_row_for_an_unreadable_file() {
    let (_dir, _store, index) = fixture("store-damaged");
    assert_eq!(index.entries().len(), 10);
    assert_eq!(index.unreadable().len(), 3);
    let unreadable: HashSet<ItemId> = index
        .unreadable()
        .iter()
        .filter_map(|u| u.path.item_id())
        .collect();
    for filter in [
        ItemFilter::default(),
        ItemFilter {
            text: Some("e".into()),
            ..ItemFilter::default()
        },
        ItemFilter {
            sort: ItemSort::Title,
            ..ItemFilter::default()
        },
        ItemFilter::preset(Preset::OpenTodos),
        ItemFilter {
            kind: Some(Kind::Note),
            ..ItemFilter::default()
        },
    ] {
        let got = items(&index, &filter);
        assert_eq!(got.total, 10);
        let seen: Vec<ItemId> = ids(&got.rows);
        let unique: HashSet<_> = seen.iter().collect();
        assert_eq!(unique.len(), seen.len(), "a row twice: {filter:?}");
        assert!(seen.iter().all(|id| index.get(id).is_some()));
        assert!(seen.iter().all(|id| !unreadable.contains(id)));
    }
    let got = items(&index, &ItemFilter::default());
    assert_eq!(got.rows.len(), 10);
    // Lost rows come last; the readable tree comes first and is not lost.
    let first_lost = got.rows.iter().position(|r| r.lost).unwrap();
    assert!(got.rows[..first_lost].iter().all(|r| !r.lost));
    assert!(got.rows[first_lost..].iter().all(|r| r.lost));
    assert_eq!(first_lost, 4);
    // Every lost item of the index is a depth 0 row; the cycle has no rows below its members.
    for id in index.lost() {
        let row = got.rows.iter().find(|r| r.id == *id).unwrap();
        assert_eq!(row.depth, 0);
    }
    let orphan_child = got
        .rows
        .iter()
        .find(|r| r.id == id_of(&index, "01M7YTFRPJ"))
        .unwrap();
    assert_eq!((orphan_child.depth, orphan_child.lost), (1, true));
}

#[test]
fn the_five_sorts() {
    let (_dir, _store, index) = fixture("store-basic");
    let tree = items(&index, &ItemFilter::default());
    let tree_ids = ids(&tree.rows);
    let sorted = |sort| {
        items(
            &index,
            &ItemFilter {
                sort,
                ..ItemFilter::default()
            },
        )
    };

    // Due: dated first by date, undated last, ties in tree order.
    let due = sorted(ItemSort::Due);
    let lovelace = id_of(&index, "01M9SY6DNV");
    let maintenance = id_of(&index, "01M8S1XAQ5");
    assert_eq!(due.rows.len(), 12);
    assert_eq!(&ids(&due.rows)[..2], &[lovelace, maintenance]);
    let rest: Vec<ItemId> = tree_ids
        .iter()
        .copied()
        .filter(|id| *id != lovelace && *id != maintenance)
        .collect();
    assert_eq!(&ids(&due.rows)[2..], rest.as_slice());
    assert!(
        due.rows
            .iter()
            .all(|r| r.depth == 0 && r.matched && !r.open)
    );
    assert!(due.rows.iter().any(|r| r.has_children));

    // Updated: newest first, ties in tree order.
    let updated = sorted(ItemSort::Updated);
    let mut expected = tree_ids.clone();
    expected.sort_by_key(|id| std::cmp::Reverse(index.get(id).unwrap().updated));
    assert_eq!(ids(&updated.rows), expected);

    // Title: without case, ties by id.
    let title = sorted(ItemSort::Title);
    let mut expected = tree_ids.clone();
    expected.sort_by_key(|id| (index.get(id).unwrap().title.to_lowercase(), *id));
    assert_eq!(ids(&title.rows), expected);

    // Best with no text is the tree itself; Tree is the default.
    assert_eq!(sorted(ItemSort::Best), tree);
    assert_eq!(sorted(ItemSort::Tree), tree);
    let filtered = |sort| {
        items(
            &index,
            &ItemFilter {
                labels: vec!["maintenance".into()],
                sort,
                ..ItemFilter::default()
            },
        )
    };
    assert_eq!(filtered(ItemSort::Best), filtered(ItemSort::Tree));
    assert!(filtered(ItemSort::Best).rows.iter().any(|r| !r.matched));
}

#[test]
fn title_sort_ignores_case_and_breaks_ties_by_id() {
    let dir = copy("store-v12");
    let (store, index) = open(&dir);
    for title in ["banana", "Apple", "cherry", "apple", "BANANA split"] {
        ops::create_item(
            &store,
            &index,
            NewItem {
                title: title.into(),
                ..Default::default()
            },
            "test",
        )
        .unwrap();
    }
    let index = Index::build(&store).unwrap();
    let got = items(
        &index,
        &ItemFilter {
            sort: ItemSort::Title,
            ..ItemFilter::default()
        },
    );
    let titles: Vec<String> = got
        .rows
        .iter()
        .map(|r| index.get(&r.id).unwrap().title.to_lowercase())
        .collect();
    let mut sorted = titles.clone();
    sorted.sort();
    assert_eq!(titles, sorted);
    let apples: Vec<ItemId> = got
        .rows
        .iter()
        .filter(|r| {
            index
                .get(&r.id)
                .unwrap()
                .title
                .eq_ignore_ascii_case("apple")
        })
        .map(|r| r.id)
        .collect();
    assert_eq!(apples.len(), 2);
    assert!(apples[0] < apples[1]);
    let position = |title: &str| {
        got.rows
            .iter()
            .position(|r| index.get(&r.id).unwrap().title == title)
            .unwrap()
    };
    assert!(position("banana") < position("BANANA split"));
    assert!(position("BANANA split") < position("cherry"));
}

/// A copy of `store-basic` where the done and the cancelled todo have due dates.
fn dated_copy() -> (tempfile::TempDir, Store, Index) {
    let dir = copy("store-basic");
    for file in [
        "items/01M7Q2QA2TPJ05ZW666J0EXH48.md",
        "items/01M8XTP8BSYMGJHS4EQ884F7XP.md",
    ] {
        let path = dir.path().join(file);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[todo]\n") && !text.contains("due = "));
        fs::write(
            path,
            text.replacen("[todo]\n", "[todo]\ndue = \"2026-01-01\"\n", 1),
        )
        .unwrap();
    }
    let (store, index) = open(&dir);
    (dir, store, index)
}

#[test]
fn overdue_and_this_week_around_a_due_date() {
    // Lovelace (open) is due 2026-12-20; Johnson (done) and the PSU (cancelled) are due 2026-01-01.
    let (_dir, _store, index) = dated_copy();
    let lovelace = id_of(&index, "01M9SY6DNV");
    let johnson = id_of(&index, "01M7Q2QA2T");
    let psu = id_of(&index, "01M8XTP8BS");
    let at = |due, today| {
        let filter = ItemFilter {
            due,
            sort: ItemSort::Title,
            ..ItemFilter::default()
        };
        matched_ids(&index.items(&filter, today, usize::MAX))
    };
    let on_lovelace = |due, today| at(due, today).contains(&lovelace);
    for (today, overdue, week) in [
        (date(2026, 12, 19), false, true),
        (date(2026, 12, 20), false, true),
        (date(2026, 12, 21), true, false),
        (date(2026, 12, 14), false, true),
        (date(2026, 12, 13), false, false),
    ] {
        assert_eq!(on_lovelace(DueFilter::Overdue, today), overdue, "{today}");
        assert_eq!(on_lovelace(DueFilter::ThisWeek, today), week, "{today}");
        // A done or a cancelled todo is never overdue, whatever its date.
        let overdue_ids = at(DueFilter::Overdue, today);
        assert!(!overdue_ids.contains(&johnson) && !overdue_ids.contains(&psu));
    }
    // The 2027 todo is overdue only after its day, and the done one is "dated".
    let maintenance = id_of(&index, "01M8S1XAQ5");
    assert!(!at(DueFilter::Overdue, date(2027, 1, 12)).contains(&maintenance));
    assert!(at(DueFilter::Overdue, date(2027, 1, 13)).contains(&maintenance));
    let dated = at(DueFilter::Dated, TODAY);
    assert_eq!(dated.len(), 4);
    assert!(dated.contains(&johnson) && dated.contains(&psu));
    // Undated is every other item, notes included.
    let undated = at(DueFilter::Undated, TODAY);
    assert_eq!(undated.len(), 8);
    assert!(undated.iter().all(|id| !dated.contains(id)));
    // The last day of the window, and the day after.
    assert!(at(DueFilter::ThisWeek, date(2026, 12, 14)).contains(&lovelace));
    assert!(at(DueFilter::ThisWeek, date(2027, 1, 6)).contains(&maintenance));
    assert!(!at(DueFilter::ThisWeek, date(2027, 1, 5)).contains(&maintenance));
    // The Overdue preset adds kind=todo and the due sort.
    let preset = index.items(&ItemFilter::preset(Preset::Overdue), date(2027, 2, 1), 99);
    assert_eq!(
        ids(&preset.rows),
        [lovelace, maintenance],
        "the done and the cancelled todo are not overdue"
    );
}

#[test]
fn limit_truncates_and_counts() {
    let (_dir, _store, index) = fixture("store-basic");
    let filter = ItemFilter::default();
    let got = index.items(&filter, TODAY, 3);
    assert_eq!(got.rows.len(), 3);
    assert!(got.truncated);
    assert_eq!((got.matches, got.total), (12, 12));
    assert_eq!(
        ids(&got.rows),
        ids(&items(&index, &filter).rows)[..3].to_vec()
    );
    for (limit, truncated) in [(12, false), (11, true), (13, false), (0, true)] {
        let got = index.items(&filter, TODAY, limit);
        assert_eq!(got.rows.len(), limit.min(12));
        assert_eq!(got.truncated, truncated, "{limit}");
    }
    // The same for a flat list, a filtered tree and a text sorted by best match.
    for filter in [
        ItemFilter {
            sort: ItemSort::Due,
            ..ItemFilter::default()
        },
        ItemFilter {
            labels: vec!["hpc".into()],
            ..ItemFilter::default()
        },
        ItemFilter {
            text: Some("o".into()),
            sort: ItemSort::Best,
            ..ItemFilter::default()
        },
    ] {
        let all = items(&index, &filter);
        assert!(all.rows.len() > 3);
        let got = index.items(&filter, TODAY, 3);
        assert_eq!(got.rows, all.rows[..3]);
        assert!(got.truncated);
        assert_eq!((got.matches, got.total), (all.matches, 12));
    }
    // A match counts before the limit and a truncated tree still lists ancestors first.
    let filter = ItemFilter {
        text: Some("project code request".into()),
        ..ItemFilter::default()
    };
    let got = index.items(&filter, TODAY, 2);
    assert_eq!((got.rows.len(), got.matches, got.truncated), (2, 1, true));
    assert!(got.rows.iter().all(|r| !r.matched));
    assert_eq!(MAX_ITEM_ROWS, 2000);
}

#[test]
fn three_filters_as_text_on_store_v12() {
    let (_dir, _store, index) = fixture("store-v12");
    let all = items(&index, &ItemFilter::default());
    assert_eq!(
        render(&index, &all),
        [
            "*.+  Operations",
            "  *..  Onboard new user: A. Lovelace",
            "  *..  Onboard new user: G. Hopper",
            "  *..  Rebuild the login node",
            "*..  Order spare disks",
            "*..  Renew the TLS certificate",
            "*..  Retire the old scratch file system",
            "*..  Order a replacement PSU",
            "*..  Runbook: Slurm",
        ]
    );
    let todos = items(&index, &ItemFilter::preset(Preset::OpenTodos));
    assert_eq!(
        render(&index, &todos),
        [
            "*..  Onboard new user: A. Lovelace",
            "*..  Onboard new user: G. Hopper",
            "*..  Rebuild the login node",
            "*..  Order spare disks",
            "*..  Renew the TLS certificate",
        ]
    );
    let search = items(
        &index,
        &ItemFilter {
            text: Some("lovelace".into()),
            ..ItemFilter::default()
        },
    );
    assert_eq!(
        render(&index, &search),
        ["-v+  Operations", "  *..  Onboard new user: A. Lovelace"]
    );
    assert_eq!((search.matches, search.total), (1, 9));
    for rows in [&all, &todos, &search] {
        for line in render(&index, rows) {
            println!("{line}");
        }
        println!("--");
    }
}

#[test]
fn the_query_writes_nothing() {
    let (dir, store, index) = fixture("store-v12");
    let before = files(dir.path());
    let seq = store.head_seq();
    for sort in ItemSort::ALL {
        for state in ItemState::ALL {
            for due in DueFilter::ALL {
                let filter = ItemFilter {
                    text: Some("o".into()),
                    state,
                    due,
                    sort,
                    ..ItemFilter::default()
                };
                let first = index.items(&filter, TODAY, 5);
                assert_eq!(first, index.items(&filter, TODAY, 5), "deterministic");
            }
        }
    }
    assert_eq!(files(dir.path()), before);
    assert_eq!(store.head_seq(), seq);
}

// ---- the codecs ----

#[test]
fn the_default_filter_has_empty_codecs() {
    let filter = ItemFilter::default();
    assert!(filter.is_default());
    assert_eq!(filter.to_query(), "");
    assert_eq!(filter.to_words(), "");
    assert_eq!(ItemFilter::from_query(""), filter);
    assert_eq!(ItemFilter::from_query("?"), filter);
    assert_eq!(ItemFilter::from_words("   "), filter);
}

#[test]
fn to_query_writes_what_differs_in_the_order_of_the_contract() {
    let root = ItemId::from_parts(7, 9);
    let filter = ItemFilter {
        text: Some("slurm & more".into()),
        kind: Some(Kind::Todo),
        state: ItemState::Open,
        labels: vec!["onboarding".into(), "hpc".into()],
        workflow: Some("new-user-account".into()),
        due: DueFilter::ThisWeek,
        sort: ItemSort::Due,
        root: Some(root),
    };
    assert_eq!(
        filter.to_query(),
        format!(
            "q=slurm%20%26%20more&kind=todo&state=open&label=hpc&label=onboarding\
             &workflow=new-user-account&due=week&sort=due&root={root}"
        )
    );
    assert_eq!(ItemFilter::from_query(&filter.to_query()), {
        let mut sorted = filter.clone();
        sorted.labels.sort();
        sorted
    });
    for preset in [
        Preset::OpenTodos,
        Preset::Blocked,
        Preset::Overdue,
        Preset::Done,
    ] {
        let filter = ItemFilter::preset(preset);
        assert_eq!(ItemFilter::from_query(&filter.to_query()), filter);
    }
    assert_eq!(
        ItemFilter::preset(Preset::OpenTodos).to_query(),
        "kind=todo&state=open&sort=due"
    );
    assert_eq!(
        ItemFilter::preset(Preset::Overdue).to_query(),
        "kind=todo&due=overdue&sort=due"
    );
    // A text that is not UTF-8 safe to type still travels.
    let odd = ItemFilter {
        text: Some("東京 café + 100% =&#".into()),
        ..ItemFilter::default()
    };
    assert_eq!(ItemFilter::from_query(&odd.to_query()), odd);
    assert!(odd.to_query().is_ascii());
}

#[test]
fn the_address_ignores_what_it_does_not_understand() {
    let id = ItemId::from_parts(3, 4);
    let got = ItemFilter::from_query(
        "?foo=1&open=01M8RQKRF80000000000000001&kind=zzz&state=nope&label=BAD!&label=hpc\
         &label=hpc&label=a&label=&q=&sort=due&sort=whatever&due=soon&workflow=Not%20A%20Slug\
         &root=xyz&flag&=x&root=&state=&q",
    );
    assert_eq!(
        got,
        ItemFilter {
            labels: vec!["a".into(), "hpc".into()],
            sort: ItemSort::Due,
            ..ItemFilter::default()
        }
    );
    // The raw string of a browser's GET form: repeated labels, `+`, `%20`, `%26` and non-ASCII.
    let got = ItemFilter::from_query(&format!(
        "q=a+b%20c%26d+%E6%9D%B1%E4%BA%AC&label=x&label=b&label=x&root={id}&state=blocked"
    ));
    assert_eq!(got.text.as_deref(), Some("a b c&d 東京"));
    assert_eq!(got.labels, ["b", "x"]);
    assert_eq!((got.root, got.state), (Some(id), ItemState::Blocked));
    assert_eq!(
        ItemFilter::from_query("label=b&label=a").labels,
        ["a", "b"],
        "labels are sorted (§5.4)"
    );
    // A malformed percent escape, or bytes that are not UTF-8, drops that pair and nothing else.
    for query in [
        "q=%zz&kind=note",
        "q=100%&kind=note",
        "q=%4&kind=note",
        "q=%FF%FE&kind=note",
        "%zz=1&kind=note&label=%G1",
    ] {
        let got = ItemFilter::from_query(query);
        assert_eq!(
            got,
            ItemFilter {
                kind: Some(Kind::Note),
                ..ItemFilter::default()
            },
            "{query}"
        );
    }
    // An encoded key is a key.
    assert_eq!(ItemFilter::from_query("%73ort=title").sort, ItemSort::Title);
    // The empty text is no text.
    assert_eq!(ItemFilter::from_query("q=").text, None);
}

#[test]
fn every_field_set_round_trips_through_the_address() {
    let filter = ItemFilter {
        text: Some("100% of \"a & b\" = c # d + e 東京".into()),
        kind: Some(Kind::Note),
        state: ItemState::Cancelled,
        labels: vec!["a-b".into(), "hpc".into(), "z_9".into()],
        workflow: Some("new-user-account".into()),
        due: DueFilter::Undated,
        sort: ItemSort::Updated,
        root: Some(ItemId::from_parts(1_700_000_000_000, 42)),
    };
    let query = filter.to_query();
    assert!(query.is_ascii() && !query.contains(' ') && !query.contains('#'));
    assert_eq!(ItemFilter::from_query(&query), filter);
    assert_eq!(ItemFilter::from_query(&format!("?{query}")), filter);
}

#[test]
fn the_filter_line_reads_words() {
    let got = ItemFilter::from_words(
        "slurm kind:todo STATE:Open #hpc #onboarding due:overdue sort:due workflow:onboarding user",
    );
    assert_eq!(
        got,
        ItemFilter {
            text: Some("slurm user".into()),
            kind: Some(Kind::Todo),
            state: ItemState::Open,
            labels: vec!["hpc".into(), "onboarding".into()],
            workflow: Some("onboarding".into()),
            due: DueFilter::Overdue,
            sort: ItemSort::Due,
            root: None,
        }
    );
    // `:` is text unless the key is one of ours; an unknown value and a malformed label are ignored.
    let got =
        ItemFilter::from_words("12:30 https://example.org kind:thing state: #Bad! # #ok due:later");
    assert_eq!(got.text.as_deref(), Some("12:30 https://example.org"));
    assert_eq!(got.labels, ["ok"]);
    assert_eq!(
        (got.kind, got.state, got.due),
        (None, ItemState::All, DueFilter::Any)
    );
    // A quoted part is text, whatever it holds; an open quote runs to the end.
    let got = ItemFilter::from_words(r##""kind:todo" "#x" a "say \"hi\" \\ now" "tail"##);
    assert_eq!(
        got.text.as_deref(),
        Some(r##"kind:todo #x a say "hi" \ now tail"##)
    );
    assert_eq!(got.kind, None);
    assert!(got.labels.is_empty());
}

#[test]
fn to_words_quotes_a_text_that_would_be_read_as_something_else() {
    let words = |text: &str| {
        ItemFilter {
            text: Some(text.into()),
            ..ItemFilter::default()
        }
        .to_words()
    };
    assert_eq!(words("slurm accounts"), "slurm accounts");
    assert_eq!(words("12:30"), "\"12:30\"");
    assert_eq!(words("#hpc"), "\"#hpc\"");
    assert_eq!(words("see #hpc"), "\"see #hpc\"");
    assert_eq!(words("say \"hi\""), r#""say \"hi\"""#);
    assert_eq!(words("two  spaces"), "\"two  spaces\"");
    assert_eq!(words("a # b"), "\"a # b\"");
    assert_eq!(words("tab\there"), "\"tab\there\"");
    let filter = ItemFilter {
        text: Some("a:b".into()),
        kind: Some(Kind::Note),
        state: ItemState::Cancelled,
        labels: vec!["z".into(), "a".into()],
        workflow: Some("simple".into()),
        due: DueFilter::Undated,
        sort: ItemSort::Title,
        root: Some(ItemId::from_parts(1, 1)),
    };
    assert_eq!(
        filter.to_words(),
        "\"a:b\" kind:note state:cancelled #a #z workflow:simple due:none sort:title"
    );
    let back = ItemFilter::from_words(&filter.to_words());
    assert_eq!(
        back,
        ItemFilter {
            labels: vec!["a".into(), "z".into()],
            root: None,
            ..filter
        }
    );
}

#[test]
fn serde_reads_a_filter_with_missing_fields() {
    let filter: ItemFilter = serde_json::from_str("{}").unwrap();
    assert_eq!(filter, ItemFilter::default());
    let filter: ItemFilter = serde_json::from_str(
        r#"{"q":"x","kind":"todo","state":"active","label":["a"],"due":"week","sort":"best"}"#,
    )
    .unwrap();
    assert_eq!(filter.text.as_deref(), Some("x"));
    assert_eq!(
        (filter.kind, filter.state, filter.due, filter.sort),
        (
            Some(Kind::Todo),
            ItemState::Active,
            DueFilter::ThisWeek,
            ItemSort::Best
        )
    );
    assert_eq!(
        serde_json::to_string(&ItemFilter::default()).unwrap(),
        r#"{"state":"all","due":"any","sort":"tree"}"#
    );
    let text = serde_json::to_string(&filter).unwrap();
    assert_eq!(serde_json::from_str::<ItemFilter>(&text).unwrap(), filter);
    for state in ItemState::ALL {
        assert_eq!(ItemState::parse(state.as_str()), Some(state));
        assert_eq!(
            serde_json::to_string(&state).unwrap(),
            format!("\"{}\"", state.as_str())
        );
    }
    for due in DueFilter::ALL {
        assert_eq!(DueFilter::parse(due.as_str()), Some(due));
        assert_eq!(
            serde_json::to_string(&due).unwrap(),
            format!("\"{}\"", due.as_str())
        );
    }
    for sort in ItemSort::ALL {
        assert_eq!(ItemSort::parse(sort.as_str()), Some(sort));
        assert_eq!(
            serde_json::to_string(&sort).unwrap(),
            format!("\"{}\"", sort.as_str())
        );
    }
    assert_eq!(ItemState::parse("nope"), None);
}

fn filter_strategy() -> impl Strategy<Value = ItemFilter> {
    let tag = "[a-z0-9][a-z0-9_-]{0,10}";
    let slug = "[a-z0-9]{1,6}(-[a-z0-9]{1,6}){0,2}";
    let text = prop_oneof![
        Just(None),
        "[ -~]{1,12}".prop_map(Some),
        ".{1,12}".prop_map(Some),
        "[a-z #:\"\\\\\t]{1,12}".prop_map(Some),
    ];
    (
        text,
        proptest::option::of(prop_oneof![Just(Kind::Note), Just(Kind::Todo)]),
        proptest::sample::select(ItemState::ALL.to_vec()),
        proptest::collection::vec(tag, 0..4),
        proptest::option::of(slug),
        proptest::sample::select(DueFilter::ALL.to_vec()),
        proptest::sample::select(ItemSort::ALL.to_vec()),
        proptest::option::of((any::<u64>(), any::<u128>())),
    )
        .prop_map(
            |(text, kind, state, mut labels, workflow, due, sort, root)| {
                labels.sort();
                labels.dedup();
                ItemFilter {
                    text: text.filter(|t: &String| !t.is_empty()),
                    kind,
                    state,
                    labels,
                    workflow,
                    due,
                    sort,
                    root: root.map(|(t, r)| ItemId::from_parts(t & ((1 << 48) - 1), r)),
                }
            },
        )
}

proptest! {
    #[test]
    fn the_query_string_round_trips(filter in filter_strategy()) {
        prop_assert_eq!(ItemFilter::from_query(&filter.to_query()), filter.clone());
        prop_assert_eq!(filter.is_default(), filter.to_query().is_empty());
    }

    #[test]
    fn the_filter_line_round_trips_without_a_root(filter in filter_strategy()) {
        let filter = ItemFilter { root: None, ..filter };
        prop_assert_eq!(ItemFilter::from_words(&filter.to_words()), filter);
    }

    #[test]
    fn the_codecs_never_panic(text in ".{0,40}") {
        let a = ItemFilter::from_query(&text);
        let b = ItemFilter::from_words(&text);
        prop_assert!(a.labels.windows(2).all(|w| w[0] < w[1]));
        prop_assert!(b.labels.windows(2).all(|w| w[0] < w[1]));
        prop_assert!(a.text.as_deref() != Some("") && b.text.as_deref() != Some(""));
    }
}

// ---- a store of 5,000 items ----

#[test]
fn five_thousand_items_answer_within_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    drop(Store::init(dir.path(), "benchmark").unwrap());
    let items_dir = dir.path().join("items");
    fs::create_dir_all(&items_dir).unwrap();
    for n in 0..5000u128 {
        let id = ItemId::from_parts(0, n);
        let parent = if n == 0 {
            String::new()
        } else {
            format!("parent = \"{}\"\n", ItemId::from_parts(0, (n - 1) / 4))
        };
        let (kind, todo) = if n % 3 == 0 {
            (
                "todo",
                format!(
                    "\n[todo]\nworkflow = \"simple\"\nstate = \"open\"\ndue = \"2027-01-{:02}\"\n\n[[todo.stages]]\nid = \"aaaaaa\"\nname = \"Work\"\nstatus = \"{}\"\n",
                    n % 28 + 1,
                    if n % 2 == 0 { "in_progress" } else { "blocked" }
                ),
            )
        } else {
            ("note", String::new())
        };
        let doc = format!(
            "+++\nid = \"{id}\"\nkind = \"{kind}\"\ntitle = \"Item {n} about topic {}\"\n{parent}position = \"U\"\ntags = [\"t{}\"]\ncreated = \"1970-01-01T00:00:00Z\"\nupdated = \"1970-01-01T00:00:{:02}Z\"\n{todo}+++\n\nBody of {n}.\n",
            n % 97,
            n % 7,
            n % 60
        );
        fs::write(items_dir.join(format!("{id}.md")), doc).unwrap();
    }
    let store = Store::open(dir.path()).unwrap();
    let index = Index::build(&store).unwrap();
    assert_eq!(index.entries().len(), 5000);
    let before = files(dir.path());

    let filters = [
        ("no filter, tree", ItemFilter::default()),
        (
            "text, tree",
            ItemFilter {
                text: Some("topic 42".into()),
                ..ItemFilter::default()
            },
        ),
        (
            "text, best",
            ItemFilter {
                text: Some("body of 4".into()),
                sort: ItemSort::Best,
                ..ItemFilter::default()
            },
        ),
        ("open todos by due", ItemFilter::preset(Preset::OpenTodos)),
        (
            "label and state, tree",
            ItemFilter {
                labels: vec!["t3".into()],
                state: ItemState::Blocked,
                ..ItemFilter::default()
            },
        ),
        (
            "title sort",
            ItemFilter {
                sort: ItemSort::Title,
                ..ItemFilter::default()
            },
        ),
        (
            "updated sort",
            ItemFilter {
                sort: ItemSort::Updated,
                ..ItemFilter::default()
            },
        ),
    ];
    for (name, filter) in &filters {
        let start = std::time::Instant::now();
        let got = index.items(filter, TODAY, MAX_ITEM_ROWS);
        let elapsed = start.elapsed();
        println!(
            "items {name}: {} rows of {} matches, {:?}",
            got.rows.len(),
            got.matches,
            elapsed
        );
        assert_eq!(got.total, 5000);
        assert!(got.rows.len() <= MAX_ITEM_ROWS);
        assert!(
            elapsed < std::time::Duration::from_secs(1),
            "{name} missed the budget of index_benchmark.rs: {elapsed:?}"
        );
    }
    let all = index.items(&ItemFilter::default(), TODAY, MAX_ITEM_ROWS);
    assert_eq!((all.rows.len(), all.truncated), (MAX_ITEM_ROWS, true));
    assert_eq!(all.matches, 5000);
    assert_eq!(files(dir.path()), before);
}
