use noted_core::graph::Node::{Bend, Child, Here, MoreChildren, Parent, Stage as S};
use noted_core::graph::{Layout, Node, cycle_groups, layout, tracker_links};
use noted_core::limits::{GRAPH_MAX_CHILDREN, GRAPH_MAX_NODES};
use noted_core::ops::{self, Placement};
use noted_core::{Expect, Index, ItemId, Stage, StageStatus, Store, Todo, WorkState, work_state};
use proptest::prelude::*;
use std::{fs, path::Path};

fn stages(needs: &[&[usize]]) -> Vec<Stage> {
    needs
        .iter()
        .enumerate()
        .map(|(i, needs)| Stage {
            id: i.to_string(),
            name: format!("stage {i}"),
            status: StageStatus::NotStarted,
            needs: needs.iter().map(usize::to_string).collect(),
            note: None,
            updated: None,
            extra: Default::default(),
        })
        .collect()
}

#[test]
fn chain_diamond_and_duplicate_ids() {
    let chain = layout(&stages(&[&[1], &[2], &[]]), false, 0).unwrap();
    assert_eq!(chain.layers, [vec![S(2)], vec![S(1)], vec![S(0)]]);
    let diamond = layout(&stages(&[&[], &[0], &[0], &[1, 2]]), false, 0).unwrap();
    assert_eq!(diamond.layers, [vec![S(0)], vec![S(1), S(2)], vec![S(3)]]);
    let mut duplicate = stages(&[&[], &[], &[0, 0, 2, 3]]);
    duplicate[1].id = "0".into();
    let drawing = layout(&duplicate, false, 0).unwrap();
    assert_eq!(drawing.layers, [vec![S(0), S(1)], vec![S(2)]]);
    assert_eq!(drawing.edges.len(), 1);
    assert_eq!((drawing.edges[0].from, drawing.edges[0].to), (0, 2));
    assert_eq!(drawing.position(3), None);
}

#[test]
fn overlapping_cycles_break_only_internal_backward_edges() {
    let drawing = layout(&stages(&[&[1, 3], &[0, 2], &[1], &[]]), true, 2).unwrap();
    let broken: Vec<_> = drawing
        .edges
        .iter()
        .filter(|e| e.broken)
        .map(|e| {
            assert!(e.bends.is_empty());
            (e.from, e.to)
        })
        .collect();
    assert_eq!(broken, [(1, 0), (2, 1)]);
    assert_eq!(
        drawing.layers,
        [
            vec![Child(0), Child(1)],
            vec![S(3)],
            vec![S(0)],
            vec![S(1)],
            vec![S(2)],
            vec![Parent]
        ]
    );
}

#[test]
fn sweeps_keep_unlinked_slots_and_use_lowest_index_anchors() {
    // Two components and an isolate. Equal means in the down pass stay in
    // stage order; the up pass then moves stage 2 before stage 0.
    let drawing = layout(&stages(&[&[], &[], &[], &[], &[], &[2], &[0, 4]]), true, 1).unwrap();
    assert_eq!(
        drawing.layers,
        [
            vec![Child(0)],
            vec![S(2), S(1), S(0), S(3), S(4)],
            vec![S(5), S(6)],
            vec![Parent]
        ]
    );
    assert_eq!(drawing.link_edges, [(Child(0), S(0)), (S(5), Parent)]);
    let drawing = layout(&stages(&[&[], &[], &[1], &[0]]), true, 1).unwrap();
    assert_eq!(
        drawing.layers,
        [
            vec![Child(0)],
            vec![S(0), S(1)],
            vec![S(3), S(2)],
            vec![Parent]
        ]
    );
    assert_eq!(drawing.link_edges, [(Child(0), S(0)), (S(2), Parent)]);
}

fn child_rows(count: usize) -> Vec<Node> {
    let mut rows: Vec<_> = (0..count.min(8)).map(Child).collect();
    if count > 8 {
        rows.push(MoreChildren(count - 8));
    }
    rows
}

fn check_relations(drawing: &Layout, count: usize, parent: bool, first: Node, last: Node) {
    let children = child_rows(count);
    if !children.is_empty() {
        assert_eq!(drawing.layers.first(), Some(&children));
    }
    let mut edges: Vec<_> = children.into_iter().map(|row| (row, first)).collect();
    if parent {
        assert_eq!(drawing.layers.last().unwrap(), &[Parent]);
        edges.push((last, Parent));
    }
    assert_eq!(drawing.link_edges, edges);
}

#[test]
fn relation_matrix_preserves_rows_and_shifts_bends() {
    let triangle = stages(&[&[], &[0], &[0, 1]]);
    for parent in [false, true] {
        for count in [0, GRAPH_MAX_CHILDREN, GRAPH_MAX_CHILDREN + 1, usize::MAX] {
            let offset = usize::from(count != 0);
            let drawing = layout(&triangle, parent, count).unwrap();
            check_relations(&drawing, count, parent, S(0), S(2));
            assert_eq!(drawing.layers.len(), offset + 3 + usize::from(parent));
            assert_eq!(
                drawing.layers[offset..offset + 3],
                [vec![S(0)], vec![S(1), Bend(1)], vec![S(2)]]
            );
            assert_eq!(drawing.position(1), Some((offset + 1, 0)));
            assert_eq!(drawing.edges[1].bends, [(offset + 1, 1)]);
            let empty = layout(&[], parent, count).unwrap();
            check_relations(&empty, count, parent, Here, Here);
            assert!(empty.edges.is_empty());
            assert_eq!(empty.position(0), None);
            if parent || count != 0 {
                assert_eq!(empty.layers.len(), offset + 1 + usize::from(parent));
                assert_eq!(empty.layers[offset], [Here]);
            } else {
                assert!(empty.layers.is_empty());
            }
        }
    }
    let independent = layout(&stages(&[&[], &[]]), true, 1).unwrap();
    assert_eq!(
        independent.layers,
        [vec![Child(0)], vec![S(0), S(1)], vec![Parent]]
    );
    check_relations(&independent, 1, true, S(0), S(0));
}

#[test]
fn cap_counts_intermediate_bends_and_all_link_nodes_before_drawing() {
    let mut chain = stages(&[&[][..]; 20]);
    for (i, stage) in chain.iter_mut().enumerate().skip(1) {
        stage.needs.push((i - 1).to_string());
        if i > 1 {
            stage.needs.push("0".into());
        }
    }
    let local = layout(&chain, false, 0).unwrap();
    assert_eq!(
        local.edges.iter().map(|e| e.bends.len()).sum::<usize>(),
        171
    );
    let eight = layout(&chain, true, GRAPH_MAX_CHILDREN).unwrap();
    assert_eq!(
        eight.layers.iter().map(Vec::len).sum::<usize>(),
        GRAPH_MAX_NODES
    );
    assert_eq!(eight.layers[1..21], local.layers);
    check_relations(&eight, GRAPH_MAX_CHILDREN, true, S(0), S(19));
    assert!(layout(&chain, true, 9).is_none());
    chain[2].needs.pop();
    let local = layout(&chain, false, 0).unwrap();
    let drawing = layout(&chain, true, 9).unwrap();
    assert_eq!(
        drawing.layers.iter().map(Vec::len).sum::<usize>(),
        GRAPH_MAX_NODES
    );
    assert_eq!(drawing.layers[1..21], local.layers);
    assert_eq!(
        drawing.edges.iter().map(|e| e.bends.len()).sum::<usize>(),
        170
    );
    check_relations(&drawing, 9, true, S(0), S(19));
    let mut longer = chain;
    longer.extend(stages(&[&[19, 0], &[20, 0]]));
    longer[20].id = "20".into();
    longer[21].id = "21".into();
    assert!(layout(&longer, false, 0).is_none());
}

proptest! {
    #[test]
    fn arbitrary_graph_places_stages_and_routes_every_effective_need(mask in prop::collection::vec(any::<u8>(), 0..=8), parent in any::<bool>(), children in 0..12usize) {
        let mut stages = stages(&vec![&[][..]; mask.len()]);
        for (stage, bits) in stages.iter_mut().zip(&mask) {
            stage.needs = (0..mask.len()).filter(|i| bits & (1 << i) != 0).map(|i| i.to_string()).collect();
        }
        let todo = Todo::new(None, stages);
        let groups = cycle_groups(&todo);
        let drawing = layout(&todo.stages, parent, children).unwrap();
        prop_assert_eq!(&drawing, &layout(&todo.stages, parent, children).unwrap());
        let mut placed: Vec<_> = drawing.layers.iter().flatten().filter_map(|n| if let S(i) = n { Some(*i) } else { None }).collect();
        placed.sort_unstable();
        prop_assert_eq!(placed, (0..mask.len()).collect::<Vec<_>>());
        let mut expected = Vec::new();
        for (to, bits) in mask.iter().enumerate() {
            for from in 0..mask.len() {
                if from != to && bits & (1 << from) != 0 { expected.push((from, to)); }
            }
        }
        prop_assert_eq!(drawing.edges.iter().map(|e| (e.from, e.to)).collect::<Vec<_>>(), expected);
        for (i, e) in drawing.edges.iter().enumerate() {
            prop_assert_eq!(e.broken, e.from > e.to && groups.iter().any(|g| g.contains(&e.from) && g.contains(&e.to)));
            if e.broken { prop_assert!(e.bends.is_empty()); continue; }
            let (mut prev, _) = drawing.position(e.from).unwrap();
            for &(layer, row) in &e.bends {
                prop_assert_eq!(layer, prev + 1);
                prop_assert_eq!(drawing.layers[layer][row], Bend(i));
                prev = layer;
            }
            prop_assert_eq!(drawing.position(e.to).unwrap().0, prev + 1);
        }
    }
}

fn copy_tree(src: &Path, dst: &Path) {
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let dest = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir(&dest).unwrap();
            copy_tree(&entry.path(), &dest);
        } else {
            fs::copy(entry.path(), dest).unwrap();
        }
    }
}

#[test]
fn fixture_t3_cycle_and_t1_own_progress_after_move() {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12"),
        dir.path(),
    );
    let store = Store::open(dir.path()).unwrap();
    let index = Index::build(&store).unwrap();
    let t3 = index.resolve("01M8RQKVD").unwrap();
    let todo = ops::load_item(&store, &t3).unwrap().0.todo.unwrap();
    let drawing = layout(&todo.stages, false, 0).unwrap();
    assert_eq!(drawing.layers, [vec![S(0), S(1)], vec![S(2)]]);
    let broken: Vec<_> = drawing
        .edges
        .iter()
        .filter(|e| e.broken)
        .map(|e| {
            assert!(e.bends.is_empty());
            (&*todo.stages[e.to].name, &*todo.stages[e.from].name)
        })
        .collect();
    assert_eq!(broken, [("Reinstall", "Test")]);

    let t1 = index.resolve("01M8RQKSEG").unwrap();
    let t5 = index.resolve("01M8RQKXBG").unwrap();
    assert!(index.roots().contains(&t5));
    ops::move_item(
        &store,
        &index,
        &t5,
        Placement::Last(Some(t1)),
        Expect::Hash(index.get(&t5).unwrap().hash),
        "test",
    )
    .unwrap();
    let index = Index::build(&store).unwrap();
    let links = tracker_links(&index, &t1);
    assert!(links.parent.is_none()); // T1's raw parent is a note.
    assert_eq!(links.children, [index.get(&t5).unwrap()]);
    let parent = tracker_links(&index, &t5).parent.unwrap();
    assert!(std::ptr::eq(parent, index.get(&t1).unwrap()));
    assert_eq!(work_state(parent), Some(WorkState::InProgress));
    assert_eq!((parent.progress.done, parent.progress.total), (1, 3));
    let rollup = index.rollup(&t1);
    assert_eq!((rollup.done, rollup.total), (1, 4));
}

fn id(i: u32) -> ItemId {
    ItemId::from_parts(0, i.into())
}

fn write_item(dir: &Path, i: u32, parent: u32, position: &str, kind: &str, table: &str) {
    let parent = id(parent);
    let id = id(i);
    let bytes = format!(
        "+++\nid = \"{id}\"\nparent = \"{parent}\"\ntitle = \"item {i}\"\nkind = \"{kind}\"\nposition = \"{position}\"\ncreated = \"2026-01-01T00:00:00Z\"\nupdated = \"2026-01-01T00:00:00Z\"\n{table}+++\n"
    );
    fs::write(dir.join(format!("{id}.md")), bytes).unwrap();
}

#[test]
fn damaged_projection_counts_only_direct_todos_and_borrows_the_sorted_prefix() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::init(temp.path(), "projection").unwrap();
    let dir = temp.path().join("items");
    fs::create_dir_all(&dir).unwrap();
    let empty = "[todo]\nstate = \"open\"\nstages = []\n";
    let cancelled = "[todo]\nstate = \"cancelled\"\n[[todo.stages]]\nid = \"s00001\"\nname = \"one\"\nstatus = \"skipped\"\n";
    for (i, parent) in [
        (1, 2),
        (2, 1),
        (3, 99),
        (4, 98),
        (5, 5),
        (30, 11),
        (31, 13),
        (32, 15),
    ] {
        write_item(&dir, i, parent, "U", "todo", empty);
    }
    fs::write(dir.join(format!("{}.md", id(98))), "unreadable").unwrap();
    for i in 10..=22 {
        let (kind, table) = match i {
            10 => ("todo", cancelled),
            11 => ("note", ""),
            13 => ("note", empty),
            15 => ("todo", ""),
            _ => ("todo", empty),
        };
        write_item(&dir, i, 1, if i == 22 { "F" } else { "U" }, kind, table);
    }
    let index = Index::build(&store).unwrap();
    assert_eq!(index.unreadable().len(), 1);
    assert_eq!(index.unreadable()[0].path.item_id(), Some(id(98)));
    assert_eq!(index.lost(), [1, 2, 3, 4, 5].map(id));
    let links = tracker_links(&index, &id(1));
    assert_eq!(links.parent, None);
    assert_eq!(links.child_count, 10);
    assert_eq!(links.children.len(), GRAPH_MAX_CHILDREN);
    for (entry, i) in links.children.iter().zip([22, 10, 12, 14, 16, 17, 18, 19]) {
        assert!(std::ptr::eq(*entry, index.get(&id(i)).unwrap()));
        assert_eq!(entry.title, format!("item {i}"));
        assert_eq!(tracker_links(&index, &entry.id).parent, index.get(&id(1)));
    }
    let cancelled = links.children[1];
    assert_eq!(work_state(cancelled), Some(WorkState::Cancelled));
    assert_eq!((cancelled.progress.done, cancelled.progress.total), (1, 1));
    let zero = links.children[2];
    assert_eq!((zero.progress.done, zero.progress.total), (0, 0));
    for i in [2, 3, 4, 5, 11, 13, 15, 30, 31, 32, 98, 99] {
        let links = tracker_links(&index, &id(i));
        assert!(
            links.parent.is_none() && links.children.is_empty() && links.child_count == 0,
            "item {i}"
        );
    }
}
