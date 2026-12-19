//! Connectors (WP-133): the routing of `dag::paths`, the lanes, the bytes and the hooks of
//! `dag::svg`, and the tracker that draws through them. The geometry is stated here again, from
//! `DESIGN.md` §10.3 "Connectors", and not read from the module.
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
};

use dom_query::Document;
use noted_core::{
    Index, ItemId, Stage, StageStatus, Store, Todo,
    graph::{Edge, Layout, Node, TrackerLinks, layout, tracker_links},
    limits, ops,
};
use noted_server::pages::{
    dag::{self, DagNode},
    graph,
};

const X0: f64 = 2.0;
const Y0: f64 = 4.0;
const COLUMN: f64 = 248.0;
const ROW: f64 = 52.0;
const W: f64 = 200.0;
const H: f64 = 36.0;
const CHANNEL: f64 = COLUMN - W;

type P = (f64, f64);

#[derive(Debug, Clone)]
enum Seg {
    Line(P, P),
    Curve([P; 4]),
}

// Only `M`, `H` and `C` are allowed: anything else fails the test.
fn segments(d: &str) -> Vec<Seg> {
    let spaced: String = d
        .chars()
        .flat_map(|c| {
            if c.is_ascii_alphabetic() {
                vec![' ', c, ' ']
            } else {
                vec![c]
            }
        })
        .collect();
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let num = |i: usize| tokens[i].parse::<f64>().unwrap();
    let (mut i, mut now, mut out) = (0, (0.0, 0.0), Vec::new());
    while i < tokens.len() {
        match tokens[i] {
            "M" => {
                now = (num(i + 1), num(i + 2));
                i += 3;
            }
            "H" => {
                let to = (num(i + 1), now.1);
                out.push(Seg::Line(now, to));
                now = to;
                i += 2;
            }
            "C" => {
                let c = [
                    now,
                    (num(i + 1), num(i + 2)),
                    (num(i + 3), num(i + 4)),
                    (num(i + 5), num(i + 6)),
                ];
                out.push(Seg::Curve(c));
                now = c[3];
                i += 7;
            }
            other => panic!("path data has `{other}`: {d}"),
        }
    }
    out
}

fn bezier(c: &[P; 4], t: f64) -> P {
    let u = 1.0 - t;
    let (a, b, c2, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        a * c[0].0 + b * c[1].0 + c2 * c[2].0 + d * c[3].0,
        a * c[0].1 + b * c[1].1 + c2 * c[2].1 + d * c[3].1,
    )
}

// Points at most about 3 px apart along the path, ends included.
fn samples(segments: &[Seg]) -> Vec<P> {
    let mut out = Vec::new();
    for segment in segments {
        match segment {
            Seg::Line(a, b) => {
                let n = ((b.0 - a.0).hypot(b.1 - a.1) / 2.0).ceil().max(1.0) as usize;
                for k in 0..=n {
                    let t = k as f64 / n as f64;
                    out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
                }
            }
            Seg::Curve(c) => {
                let polygon: f64 = c
                    .windows(2)
                    .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
                    .sum();
                let n = (polygon / 2.0).ceil().max(1.0) as usize * 2;
                for k in 0..=n {
                    out.push(bezier(c, k as f64 / n as f64));
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
struct Boxed {
    l: f64,
    t: f64,
    r: f64,
    b: f64,
}

impl Boxed {
    fn cell(layer: usize, row: usize) -> Self {
        let (l, t) = (X0 + layer as f64 * COLUMN, Y0 + row as f64 * ROW);
        Boxed {
            l,
            t,
            r: l + W,
            b: t + H,
        }
    }
    fn mid(&self) -> f64 {
        (self.t + self.b) / 2.0
    }
}

fn cells(layout: &Layout) -> HashMap<Node, (usize, usize)> {
    let mut cells = HashMap::new();
    for (layer, nodes) in layout.layers.iter().enumerate() {
        for (row, &node) in nodes.iter().enumerate() {
            if !matches!(node, Node::Bend(_)) {
                cells.insert(node, (layer, row));
            }
        }
    }
    cells
}

struct Counts {
    paths: usize,
    curves: usize,
    straight_bends: usize,
    busiest_channel: usize,
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

// The channel of a curve and where its two control points lie, from the channel's left edge.
fn curve_lane(c: &[P; 4]) -> (usize, f64) {
    let start = c[0].0 - (X0 + W);
    let layer = (start / COLUMN).round();
    assert!(
        same(start, layer * COLUMN),
        "a curve leaves a right edge: {c:?}"
    );
    let (c1, c2, end) = (c[1].0 - c[0].0, c[2].0 - c[0].0, c[3].0 - c[0].0);
    assert!(same(c1, c2), "both controls are on the lane: {c:?}");
    assert!(
        (0.0..=end).contains(&c1) && end <= CHANNEL,
        "curve inside its channel: {c:?}"
    );
    (layer as usize, (6.0 * c1 + end) / 8.0)
}

// What `DESIGN.md` §10.3 "Connectors" says of every path of one layout.
fn check(label: &str, layout: &Layout) -> Counts {
    let cells = cells(layout);
    let all: Vec<(Node, Boxed)> = cells
        .iter()
        .map(|(&node, &(layer, row))| (node, Boxed::cell(layer, row)))
        .collect();
    let drawn: Vec<_> = layout.edges.iter().filter(|e| !e.broken).collect();
    let paths = dag::paths(layout);
    assert_eq!(
        paths.len(),
        drawn.len() + layout.link_edges.len(),
        "{label}: one path per drawn edge"
    );
    let mut counts = Counts {
        paths: paths.len(),
        curves: 0,
        straight_bends: 0,
        busiest_channel: 0,
    };
    let mut channels: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
    for path in &paths {
        let who = format!("{label}: {:?} to {:?}", path.from, path.to);
        let segs = segments(&path.d);
        let (from, to) = (cells[&path.from], cells[&path.to]);
        let (from, to) = (Boxed::cell(from.0, from.1), Boxed::cell(to.0, to.1));
        let points = samples(&segs);
        let (first, last) = (points[0], points[points.len() - 1]);
        assert!(
            same(first.0, from.r) && same(first.1, from.mid()),
            "{who}: starts on the right port, not at {first:?}"
        );
        assert!(
            same(last.0, to.l) && same(last.1, to.mid()),
            "{who}: ends on the left port, not at {last:?}"
        );
        let level = |s: &Seg, end: bool| match (s, end) {
            (Seg::Line(a, b), _) => same(a.1, b.1),
            (Seg::Curve(c), false) => same(c[0].1, c[1].1),
            (Seg::Curve(c), true) => same(c[2].1, c[3].1),
        };
        assert!(level(&segs[0], false), "{who}: leaves horizontally");
        assert!(
            level(&segs[segs.len() - 1], true),
            "{who}: arrives horizontally"
        );
        for pair in points.windows(2) {
            assert!(pair[1].0 >= pair[0].0 - 1e-9, "{who}: only goes right");
        }
        for (node, b) in &all {
            let own_source = *node == path.from;
            let own_target = *node == path.to;
            let (l, r) = (
                b.l - 2.0 - if own_target { -2.0 } else { 0.0 },
                b.r + 2.0 - if own_source { 2.0 } else { 0.0 },
            );
            let (t, bottom) = (b.t - 2.0, b.b + 2.0);
            for p in &points {
                assert!(
                    !(p.0 > l && p.0 < r && p.1 > t && p.1 < bottom),
                    "{who}: passes through {node:?} at {p:?}"
                );
            }
        }
        for segment in &segs {
            if let Seg::Curve(c) = segment {
                let (layer, middle) = curve_lane(c);
                channels.entry(layer).or_default().push(middle);
                counts.curves += 1;
            }
        }
    }
    for edge in drawn {
        let path = paths
            .iter()
            .find(|p| !p.dashed && p.from == Node::Stage(edge.from) && p.to == Node::Stage(edge.to))
            .unwrap_or_else(|| panic!("{label}: no path for {edge:?}"));
        let segs = segments(&path.d);
        for &(layer, row) in &edge.bends {
            let cell = Boxed::cell(layer, row);
            let crossed = segs.iter().any(|s| {
                matches!(s, Seg::Line(a, b)
                    if same(a.1, cell.mid()) && same(b.1, cell.mid())
                        && a.0 <= cell.l + 1e-6 && b.0 >= cell.r - 1e-6)
            });
            assert!(crossed, "{label}: {edge:?} runs straight across {cell:?}");
            counts.straight_bends += 1;
        }
    }
    for (layer, mut lanes) in channels {
        let n = lanes.len();
        counts.busiest_channel = counts.busiest_channel.max(n);
        lanes.sort_by(f64::total_cmp);
        lanes.dedup_by(|a, b| same(*a, *b));
        assert_eq!(
            lanes.len(),
            n.min(5),
            "{label}: channel after layer {layer}: {n} curves on {} lanes",
            lanes.len()
        );
        // Up to four lines are 8 px apart; five are squeezed into the band that keeps 2 px
        // from every node (6.25 px).
        let step = if lanes.len() <= 4 { 8.0 } else { 6.25 };
        for pair in lanes.windows(2) {
            assert!(
                (pair[1] - pair[0] - step).abs() < 0.02,
                "{label}: channel after layer {layer}: lanes {lanes:?} are not {step} px apart"
            );
        }
    }
    counts
}

fn copy_dir(src: &Path, dest: &Path) {
    fs::create_dir_all(dest).unwrap();
    for entry in src.read_dir().unwrap() {
        let entry = entry.unwrap();
        let target = dest.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn each_fixture_tracker(
    name: &str,
    mut f: impl FnMut(&ItemId, &Todo, &TrackerLinks<'_>, Option<&Layout>),
) -> usize {
    let temp = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
        temp.path(),
    );
    let store = Store::open(temp.path()).unwrap();
    let index = Index::build(&store).unwrap();
    let mut seen = 0;
    for entry in index.entries().into_iter().filter(|e| e.todo.is_some()) {
        let (item, _) = ops::load_item(&store, &entry.id).unwrap();
        let Some(todo) = item.todo else { continue };
        let links = tracker_links(&index, &entry.id);
        let laid = layout(&todo.stages, links.parent.is_some(), links.child_count);
        f(&entry.id, &todo, &links, laid.as_ref());
        seen += 1;
    }
    seen
}

fn stage(id: &str, status: StageStatus, needs: &[&str]) -> Stage {
    Stage {
        id: id.into(),
        name: format!("Stage {id}"),
        status,
        needs: needs.iter().map(|n| (*n).into()).collect(),
        note: None,
        updated: None,
        extra: Default::default(),
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

// A random DAG of 2 to 12 stages in a shuffled list, now and then with a cycle, with or
// without a parent and children.
fn generated(rng: &mut Rng) -> Option<(Vec<Stage>, Layout)> {
    let n = 2 + rng.below(11);
    let density = 1 + rng.below(5);
    let mut needs: Vec<Vec<usize>> = vec![Vec::new(); n];
    for to in 1..n {
        for from in 0..to {
            if rng.below(10) < density {
                needs[to].push(from);
            }
        }
    }
    if rng.below(10) == 0 {
        needs[0].push(n - 1);
    }
    let mut order: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        order.swap(i, rng.below(i + 1));
    }
    let name = |i: usize| format!("g{i}");
    let stages: Vec<Stage> = order
        .iter()
        .map(|&i| {
            let status = StageStatus::ALL[rng.below(5)];
            let needs: Vec<String> = needs[i].iter().map(|&j| name(j)).collect();
            let refs: Vec<&str> = needs.iter().map(String::as_str).collect();
            stage(&name(i), status, &refs)
        })
        .collect();
    let has_parent = rng.below(3) == 0;
    let children = if rng.below(4) == 0 {
        1 + rng.below(10)
    } else {
        0
    };
    layout(&stages, has_parent, children).map(|l| (stages, l))
}

#[test]
fn fixture_trackers_keep_out_of_every_node_box_and_end_on_the_ports() {
    let mut total = Counts {
        paths: 0,
        curves: 0,
        straight_bends: 0,
        busiest_channel: 0,
    };
    let mut todos = 0;
    for name in ["store-v12", "store-basic"] {
        todos += each_fixture_tracker(name, |id, _, _, laid| {
            if let Some(laid) = laid {
                let counts = check(&format!("{name} {id}"), laid);
                total.paths += counts.paths;
                total.curves += counts.curves;
                total.straight_bends += counts.straight_bends;
            }
        });
    }
    assert!(todos >= 8, "the fixtures hold todos: {todos}");
    assert!(total.paths >= 10, "paths were checked: {}", total.paths);
    assert!(total.curves > 0, "a curve was checked");
    assert!(total.straight_bends > 0, "a bend cell was checked");
}

#[test]
fn two_hundred_generated_dags_keep_out_of_every_node_box_and_end_on_the_ports() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut done, mut attempts) = (0, 0);
    let (mut curves, mut bends, mut busiest) = (0, 0, 0);
    while done < 200 {
        attempts += 1;
        assert!(attempts < 2000, "the generator makes layouts: {done}");
        let Some((_, laid)) = generated(&mut rng) else {
            continue;
        };
        let counts = check(&format!("generated {done}"), &laid);
        curves += counts.curves;
        bends += counts.straight_bends;
        busiest = busiest.max(counts.busiest_channel);
        done += 1;
    }
    assert!(curves > 500, "curves were checked: {curves}");
    assert!(bends > 100, "bend cells were checked: {bends}");
    assert!(busiest >= 6, "a channel held six curves: {busiest}");
}

fn hand(layers: Vec<Vec<Node>>, edges: Vec<Edge>, link_edges: Vec<(Node, Node)>) -> Layout {
    Layout {
        layers,
        edges,
        link_edges,
    }
}

fn need(from: usize, to: usize, bends: &[(usize, usize)]) -> Edge {
    Edge {
        from,
        to,
        bends: bends.to_vec(),
        broken: false,
    }
}

fn stages(layers: &[&[usize]]) -> Vec<Vec<Node>> {
    layers
        .iter()
        .map(|l| l.iter().map(|&i| Node::Stage(i)).collect())
        .collect()
}

fn lane_of(layout: &Layout, from: usize, to: usize) -> f64 {
    let paths = dag::paths(layout);
    let path = paths
        .iter()
        .find(|p| p.from == Node::Stage(from) && p.to == Node::Stage(to))
        .unwrap();
    let curves: Vec<_> = segments(&path.d)
        .into_iter()
        .filter_map(|s| match s {
            Seg::Curve(c) => Some(c),
            Seg::Line(..) => None,
        })
        .collect();
    assert_eq!(curves.len(), 1, "one curve in {}", path.d);
    curve_lane(&curves[0]).1
}

#[test]
fn six_curves_in_one_channel_use_five_lanes_and_the_sixth_takes_the_first_again() {
    // Seven prerequisites in the first layer feed the stage in row 3 of the second.
    let sources: Vec<usize> = (0..7).collect();
    let targets: Vec<usize> = (7..14).collect();
    let laid = hand(
        stages(&[&sources, &targets]),
        sources.iter().map(|&s| need(s, 10, &[])).collect(),
        vec![],
    );
    let counts = check("fan in", &laid);
    assert_eq!(counts.curves, 6, "the row of the target is straight");
    let lanes: Vec<f64> = sources
        .iter()
        .filter(|&&s| s != 3)
        .map(|&s| lane_of(&laid, s, 10))
        .collect();
    let mut sorted = lanes.clone();
    sorted.sort_by(f64::total_cmp);
    sorted.dedup_by(|a, b| same(*a, *b));
    assert_eq!(sorted.len(), 5, "five lanes for six curves: {lanes:?}");
    let shared: Vec<_> = lanes
        .iter()
        .filter(|l| lanes.iter().filter(|m| same(**l, **m)).count() == 2)
        .collect();
    assert_eq!(shared.len(), 2, "exactly one lane is used twice: {lanes:?}");
    assert!(
        shared.iter().all(|l| same(**l, sorted[0])),
        "the sixth line takes the first lane again: {lanes:?} on {sorted:?}"
    );

    // Five curves and fewer never share a lane.
    let five = hand(
        stages(&[&sources[..6], &targets[..6]]),
        (0..6).map(|s| need(s, 9, &[])).collect(),
        vec![],
    );
    assert_eq!(check("five", &five).curves, 5);
}

#[test]
fn lanes_are_ordered_so_that_lines_that_can_avoid_each_other_do() {
    // Both go down: the lower source bends first, so the upper one does not cross its start.
    let down = hand(
        stages(&[&[0, 1], &[2, 3, 4]]),
        vec![need(0, 3, &[]), need(1, 4, &[])],
        vec![],
    );
    check("down", &down);
    assert!(lane_of(&down, 1, 4) < lane_of(&down, 0, 3));
    // Both go up: the upper source bends first.
    let up = hand(
        stages(&[&[0, 1, 2], &[3, 4]]),
        vec![need(1, 3, &[]), need(2, 4, &[])],
        vec![],
    );
    check("up", &up);
    assert!(lane_of(&up, 1, 3) < lane_of(&up, 2, 4));
    // From one source, the farther target bends first.
    let fan = hand(
        stages(&[&[0, 1, 2], &[3, 4, 5]]),
        vec![need(0, 4, &[]), need(0, 5, &[])],
        vec![],
    );
    check("fan out", &fan);
    assert!(lane_of(&fan, 0, 5) < lane_of(&fan, 0, 4));
    // A single curve is in the middle of the channel.
    let one = hand(stages(&[&[0], &[1, 2]]), vec![need(0, 2, &[])], vec![]);
    check("one", &one);
    let middle = lane_of(&one, 0, 2);
    assert!(middle > 18.0 && middle < 26.0, "{middle}");
}

#[test]
fn a_long_edge_runs_straight_across_its_bend_cell_at_the_bends_row() {
    // 0 -> 3 skips the second layer through the bend cell (1, 0); 1 -> 2 is in that layer.
    let laid = hand(
        vec![
            vec![Node::Stage(0), Node::Stage(1)],
            vec![Node::Bend(0), Node::Stage(2)],
            vec![Node::Stage(3)],
        ],
        vec![need(0, 3, &[(1, 0)]), need(1, 2, &[])],
        vec![],
    );
    let counts = check("bend", &laid);
    assert_eq!(counts.straight_bends, 1);
    let path = &dag::paths(&laid)[0];
    assert_eq!(path.from, Node::Stage(0));
    assert!(
        path.d.starts_with("M202 22 H") && !path.d.contains('C'),
        "straight at row 0: {}",
        path.d
    );
}

#[test]
fn paths_are_byte_identical_on_two_runs_and_on_reordered_edge_lists() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let mut done = 0;
    while done < 40 {
        let Some((_, laid)) = generated(&mut rng) else {
            continue;
        };
        done += 1;
        let nodes: Vec<DagNode<'_>> = laid
            .layers
            .iter()
            .flatten()
            .filter(|n| !matches!(n, Node::Bend(_)))
            .map(|&n| DagNode::new(n, "x"))
            .collect();
        let first = dag::paths(&laid);
        assert_eq!(first, dag::paths(&laid.clone()), "two runs");
        let svg = dag::svg(&laid, &nodes, false).into_string();
        assert_eq!(svg, dag::svg(&laid.clone(), &nodes, false).into_string());

        // The same layout, its edge lists written the other way round (and the bends renamed).
        let count = laid.edges.len();
        let mut turned = laid.clone();
        turned.edges.reverse();
        turned.link_edges.reverse();
        for node in turned.layers.iter_mut().flatten() {
            if let Node::Bend(k) = node {
                *node = Node::Bend(count - 1 - *k);
            }
        }
        assert_eq!(first, dag::paths(&turned), "reordered edges");
        let mut shifted = laid.clone();
        shifted.edges.rotate_left(count / 2);
        let links = shifted.link_edges.len();
        shifted.link_edges.rotate_left(links / 2);
        for node in shifted.layers.iter_mut().flatten() {
            if let Node::Bend(k) = node {
                *node = Node::Bend((*k + count - count / 2) % count);
            }
        }
        assert_eq!(first, dag::paths(&shifted), "rotated edges");
        assert_eq!(svg, dag::svg(&turned, &nodes, false).into_string());
        assert_eq!(svg, dag::svg(&shifted, &nodes, false).into_string());
    }
}

fn no_style_script_or_handler(html: &str) {
    let lower = html.to_ascii_lowercase();
    assert!(!lower.contains("<script"), "no script");
    assert!(!lower.contains("<style"), "no style element");
    assert!(!lower.contains(" style="), "no style attribute");
    for part in lower.split(" on").skip(1) {
        let name: String = part.chars().take_while(char::is_ascii_lowercase).collect();
        assert!(
            !(name.len() > 2 && part[name.len()..].starts_with('=')),
            "no on* attribute: on{name}"
        );
    }
}

fn selector_count(doc: &Document, selector: &str) -> usize {
    doc.select(selector).length()
}

#[test]
fn the_fixture_trackers_keep_their_nodes_links_statuses_and_cycle_notice() {
    let mut cycles = 0;
    let mut todos = 0;
    for name in ["store-v12", "store-basic"] {
        todos += each_fixture_tracker(name, |id, todo, links, laid| {
            let html = graph::tracker(id, todo, links, laid).into_string();
            no_style_script_or_handler(&html);
            let doc = Document::from(html.as_str());
            let Some(laid) = laid else { return };
            let drawn: Vec<_> = laid.edges.iter().filter(|e| !e.broken).collect();
            assert_eq!(
                selector_count(&doc, "path.tracker-edge:not(.relation-edge)"),
                drawn.len(),
                "{name} {id}: a line per need"
            );
            assert_eq!(
                selector_count(&doc, "path.tracker-edge.relation-edge"),
                laid.link_edges.len(),
                "{name} {id}: a dashed line per relation"
            );
            for status in StageStatus::ALL {
                let class = format!("s-{}", status.as_str().replace('_', "-"));
                let want = drawn
                    .iter()
                    .filter(|e| todo.stages[e.from].status == status)
                    .count();
                assert_eq!(
                    selector_count(&doc, &format!("path.tracker-edge.{class}")),
                    want,
                    "{name} {id}: {class} lines are the prerequisites' status"
                );
            }
            assert_eq!(
                selector_count(&doc, "svg a.relation-node > rect.tracker-hit[height='44']"),
                laid.layers
                    .iter()
                    .flatten()
                    .filter(|n| matches!(n, Node::Child(_) | Node::MoreChildren(_) | Node::Parent))
                    .count(),
                "{name} {id}: a link per relation node"
            );
            assert_eq!(
                selector_count(&doc, "svg a > rect.tracker-hit[height='44']"),
                laid.layers
                    .iter()
                    .flatten()
                    .filter(|n| !matches!(n, Node::Bend(_) | Node::Here))
                    .count(),
                "{name} {id}: every node but the bends and 'This todo' links"
            );
            let broken = laid.edges.iter().filter(|e| e.broken).count();
            cycles += broken;
            assert_eq!(
                doc.select("p.tracker-hint")
                    .iter()
                    .filter(|p| p.text().starts_with("Cycle: "))
                    .count(),
                broken,
                "{name} {id}: the cycle notice"
            );
            assert!(selector_count(&doc, &format!("marker[id='arrow-{id}']")) == 1);
            assert!(
                doc.select("div.tracker-scroll[role='region'][tabindex='0']")
                    .exists()
            );
            assert!(
                !doc.select("[data-dag], [data-dag-node], [data-dag-edge], [data-dag-port]")
                    .exists()
            );
        });
    }
    assert!(todos >= 8);
    assert!(cycles > 0, "a fixture has a cycle");
}

#[test]
fn the_class_of_a_line_is_the_prerequisites_status_and_relations_are_dashed() {
    let todo = Todo::new(
        None,
        vec![
            stage("a", StageStatus::Done, &[]),
            stage("b", StageStatus::Skipped, &["a"]),
            stage("c", StageStatus::Blocked, &["b"]),
            stage("d", StageStatus::InProgress, &["c", "a"]),
            stage("e", StageStatus::NotStarted, &["d"]),
        ],
    );
    let laid = layout(&todo.stages, true, 2).unwrap();
    let nodes: Vec<DagNode<'_>> = laid
        .layers
        .iter()
        .flatten()
        .filter_map(|&n| match n {
            Node::Stage(i) => Some(DagNode {
                status: Some(todo.stages[i].status),
                ..DagNode::new(n, "stage")
            }),
            Node::Bend(_) => None,
            other => Some(DagNode::new(other, "relation")),
        })
        .collect();
    let doc = Document::from(dag::svg(&laid, &nodes, false).into_string());
    let class = |from: usize, to: usize| {
        dag::paths(&laid)
            .iter()
            .position(|p| p.from == Node::Stage(from) && p.to == Node::Stage(to))
            .map(|i| {
                doc.select("path.tracker-edge")
                    .iter()
                    .nth(i)
                    .unwrap()
                    .attr("class")
                    .unwrap()
                    .to_string()
            })
            .unwrap()
    };
    assert_eq!(class(0, 1), "tracker-edge s-done");
    assert_eq!(class(1, 2), "tracker-edge s-skipped");
    assert_eq!(class(2, 3), "tracker-edge s-blocked");
    assert_eq!(class(3, 4), "tracker-edge s-in-progress");
    assert_eq!(class(0, 3), "tracker-edge s-done");
    assert_eq!(selector_count(&doc, "path.tracker-edge.relation-edge"), 3);
    assert_eq!(
        selector_count(&doc, "path[class='tracker-edge relation-edge']"),
        3
    );
    assert!(
        dag::paths(&laid)
            .iter()
            .all(|p| p.dashed == (p.from.is_relation() || p.to.is_relation()))
    );
}

trait Relation {
    fn is_relation(&self) -> bool;
}

impl Relation for Node {
    fn is_relation(&self) -> bool {
        !matches!(self, Node::Stage(_) | Node::Bend(_))
    }
}

#[test]
fn editable_adds_the_dag_hooks_and_nothing_else() {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let (mut done, mut with_edges) = (0, 0);
    while done < 20 {
        let Some((stages, laid)) = generated(&mut rng) else {
            continue;
        };
        done += 1;
        let keys: Vec<String> = (0..stages.len()).map(|i| format!("key-{i}")).collect();
        let build = |editable: bool| {
            let nodes: Vec<DagNode<'_>> = laid
                .layers
                .iter()
                .flatten()
                .filter_map(|&n| match n {
                    Node::Bend(_) => None,
                    Node::Stage(i) => Some(DagNode {
                        status: Some(stages[i].status),
                        key: Some(keys[i].as_str()),
                        ..DagNode::new(n, "caption")
                    }),
                    other => Some(DagNode::new(other, "relation")),
                })
                .collect();
            dag::svg(&laid, &nodes, editable).into_string()
        };
        let (plain, editable) = (build(false), build(true));
        no_style_script_or_handler(&plain);
        no_style_script_or_handler(&editable);
        assert!(!plain.contains("data-dag"), "inert without `editable`");

        let doc = Document::from(editable.as_str());
        let mut want: Vec<String> = laid
            .layers
            .iter()
            .flatten()
            .filter_map(|n| match n {
                Node::Stage(i) => Some(keys[*i].clone()),
                _ => None,
            })
            .collect();
        want.sort();
        let values = |selector: &str, attribute: &str| {
            let mut v: Vec<String> = doc
                .select(selector)
                .iter()
                .map(|n| n.attr(attribute).unwrap().to_string())
                .collect();
            v.sort();
            v
        };
        assert_eq!(selector_count(&doc, "svg[data-dag]"), 1);
        assert_eq!(values("[data-dag-node]", "data-dag-node"), want);
        assert_eq!(values("[data-dag-port]", "data-dag-port"), want);
        let mut edges: Vec<String> = laid
            .edges
            .iter()
            .filter(|e| !e.broken)
            .map(|e| format!("{}:{}", keys[e.to], keys[e.from]))
            .collect();
        edges.sort();
        with_edges += edges.len();
        assert_eq!(values("[data-dag-edge]", "data-dag-edge"), edges);
        // Nothing else changes: without the hooks and the ports the markup is the plain one.
        let mut stripped = editable.clone();
        for hook in ["data-dag-node", "data-dag-edge", "data-dag-port"] {
            let open = format!(" {hook}=\"");
            while let Some(at) = stripped.find(&open) {
                let from = at + open.len();
                let end = from + stripped[from..].find('"').unwrap();
                stripped.replace_range(at..=end, "");
            }
        }
        let mut stripped = stripped.replace(" data-dag", "");
        assert_eq!(
            stripped.matches("<circle").count(),
            want.len(),
            "a port on each node"
        );
        while let Some(at) = stripped.find("<circle") {
            let end = at + stripped[at..].find("</circle>").unwrap() + "</circle>".len();
            stripped.replace_range(at..end, "");
        }
        assert_eq!(
            stripped, plain,
            "hooks and ports are all that `editable` adds"
        );
    }
    assert!(with_edges > 20);
}

#[test]
fn an_empty_layout_draws_nothing_and_more_than_the_bound_draws_no_svg() {
    let empty = Layout {
        layers: vec![],
        edges: vec![],
        link_edges: vec![],
    };
    assert!(dag::paths(&empty).is_empty());
    assert!(dag::svg(&empty, &[], false).into_string().is_empty());

    let many: Vec<Stage> = (0..=limits::GRAPH_MAX_NODES)
        .map(|i| stage(&format!("m{i}"), StageStatus::NotStarted, &[]))
        .collect();
    assert!(layout(&many, false, 0).is_none());
    let todo = Todo::new(None, many);
    let id: ItemId = "01M8RQKSEG0000000000000002".parse().unwrap();
    let links = TrackerLinks {
        parent: None,
        children: vec![],
        child_count: 0,
    };
    let html = graph::tracker(&id, &todo, &links, None).into_string();
    assert!(!html.contains("<svg"));
    assert!(html.contains("Too many dependencies to draw; the list shows them all."));
}
