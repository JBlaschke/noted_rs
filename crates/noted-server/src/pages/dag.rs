//! The graph's connectors and its SVG, one function for the item page's tracker and the
//! workflow editor's graph (§10.3 "Connectors"). Pure: the same layout gives the same bytes.
//!
//! A node is a cell of the layout's grid: 200 × 36 px boxes, 248 px between layers (a 48 px
//! channel) and 52 px between rows. A line leaves the right-middle of its prerequisite, crosses
//! each channel as one cubic Bézier with horizontal tangents that stays inside the channel,
//! runs straight across every bend cell, and enters the left-middle of its dependent on a short
//! straight stub that carries the arrowhead.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use maud::{Html, html};
use noted_core::StageStatus;
use noted_core::graph::{Layout, Node};

/// Width of a node box in px.
pub const NODE_W: usize = 200;
/// Height of a node box in px.
pub const NODE_H: usize = 36;
/// Distance between two layers in px; the channel between them is `COLUMN - NODE_W - 2 * OFFSET_X`.
pub const COLUMN: usize = 248;
/// Distance between two rows in px.
pub const ROW: usize = 52;
/// Left margin of the first layer in px.
pub const OFFSET_X: usize = 2;
/// Top margin of the first row in px.
pub const OFFSET_Y: usize = 4;

const CHANNEL: f64 = (COLUMN - NODE_W) as f64;
// A curve ends this far before the dependent's edge, so that the arrowhead's tip sits on a
// straight run; five lanes 8 px apart still fit the rest of the channel.
const STUB: f64 = 4.0;
const CURVE_END: f64 = CHANNEL - STUB;
const LANES: usize = 5;
const LANE_STEP: f64 = 8.0;
// The steep part of a curve stays inside this band of the channel. Nearer the source it would run
// along the edge of the node under or over it (a curve must keep 2 px from every box); nearer the
// target the curve would no longer end on a straight run. Up to four lines are 8 px apart in
// it; five are squeezed to 6.25 px.
const BAND_START: f64 = 11.0;
const BAND_END: f64 = 36.0;

/// Top-left corner of the cell at `layer` and `row`.
pub fn origin(layer: usize, row: usize) -> (usize, usize) {
    (OFFSET_X + layer * COLUMN, OFFSET_Y + row * ROW)
}

/// Width and height of the SVG for a layout; `None` when it has no node.
pub fn size(layout: &Layout) -> Option<(usize, usize)> {
    let rows = layout
        .layers
        .iter()
        .map(Vec::len)
        .max()
        .filter(|n| *n > 0)?;
    let layers = layout.layers.len();
    Some((
        (layers - 1) * COLUMN + OFFSET_X + NODE_W + OFFSET_X,
        (rows - 1) * ROW + OFFSET_Y + NODE_H + OFFSET_Y,
    ))
}

/// One edge of a layout as an SVG path in absolute coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgePath {
    /// The edge's source node.
    pub from: Node,
    /// The edge's target node.
    pub to: Node,
    /// The SVG path data.
    pub d: String,
    /// Link (relation) edges are dashed.
    pub dashed: bool,
}

struct Route {
    from: Node,
    to: Node,
    dashed: bool,
    // The cells the line visits: the source, every bend, the target.
    cells: Vec<(usize, usize)>,
}

fn node_key(node: Node) -> (u8, usize) {
    match node {
        Node::Stage(i) => (0, i),
        Node::Bend(i) => (1, i),
        Node::Child(i) => (2, i),
        Node::MoreChildren(n) => (3, n),
        Node::Here => (4, 0),
        Node::Parent => (5, 0),
    }
}

fn routes(layout: &Layout) -> Vec<Route> {
    let mut cells = HashMap::new();
    for (layer, nodes) in layout.layers.iter().enumerate() {
        for (row, &node) in nodes.iter().enumerate() {
            if !matches!(node, Node::Bend(_)) {
                cells.entry(node).or_insert((layer, row));
            }
        }
    }
    let mut routes = Vec::new();
    let mut add = |from: Node, to: Node, bends: &[(usize, usize)], dashed: bool| {
        let (Some(&a), Some(&b)) = (cells.get(&from), cells.get(&to)) else {
            return;
        };
        let mut chain = vec![a];
        chain.extend_from_slice(bends);
        chain.push(b);
        if !chain.windows(2).all(|w| w[1].0 > w[0].0) {
            chain = vec![a, b];
        }
        if b.0 > a.0 {
            routes.push(Route {
                from,
                to,
                dashed,
                cells: chain,
            });
        }
    };
    for edge in layout.edges.iter().filter(|e| !e.broken) {
        add(
            Node::Stage(edge.from),
            Node::Stage(edge.to),
            &edge.bends,
            false,
        );
    }
    for &(from, to) in &layout.link_edges {
        add(from, to, &[], true);
    }
    routes.sort_by_key(|r| (r.dashed, node_key(r.from), node_key(r.to)));
    routes
}

/// The x of both control points, from the channel's left edge, of the lane `position` of `count`.
fn lane(position: usize, count: usize) -> f64 {
    let step = if count > 1 {
        LANE_STEP.min((BAND_END - BAND_START) / (count - 1) as f64)
    } else {
        0.0
    };
    let middle =
        (BAND_START + BAND_END) / 2.0 + (position as f64 - (count - 1) as f64 / 2.0) * step;
    // The curve's x at t = 1/2 is (x0 + 6 * control + x3) / 8.
    (8.0 * middle - CURVE_END) / 6.0
}

// The lane of every curved hop, indexed like `Route::cells`. Lines that turn down are ordered
// from the lowest source up and farthest target first; lines that turn up from the highest
// source down: each line then bends before the ones it would otherwise cross. The first lane is
// the one nearest the source layer.
fn lanes(routes: &[Route]) -> Vec<Vec<Option<f64>>> {
    type Key = (u8, usize, usize, (u8, usize), (u8, usize), usize);
    let mut lanes: Vec<Vec<Option<f64>>> = routes
        .iter()
        .map(|r| vec![None; r.cells.len() - 1])
        .collect();
    let mut channels: BTreeMap<usize, Vec<(Key, usize, usize)>> = BTreeMap::new();
    for (index, route) in routes.iter().enumerate() {
        for (hop, pair) in route.cells.windows(2).enumerate() {
            let ((layer, from), (next, to)) = (pair[0], pair[1]);
            if next != layer + 1 || from == to {
                continue;
            }
            let (group, a, b) = if to > from {
                (0, usize::MAX - from, usize::MAX - to)
            } else {
                (1, from, to)
            };
            let key = (group, a, b, node_key(route.from), node_key(route.to), hop);
            channels.entry(layer).or_default().push((key, index, hop));
        }
    }
    for hops in channels.values_mut() {
        hops.sort();
        let count = hops.len().min(LANES);
        for (position, &(_, index, hop)) in hops.iter().enumerate() {
            lanes[index][hop] = Some(lane(position % LANES, count));
        }
    }
    lanes
}

fn num(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded}")
    }
}

fn path_data(route: &Route, lanes: &[Option<f64>]) -> String {
    let (layer, row) = route.cells[0];
    let (x, y) = origin(layer, row);
    let mut d = format!("M{} {}", x + NODE_W, y + NODE_H / 2);
    // A horizontal run is written when something else follows, so that a stub, the bend cell
    // behind it and the next run are one `H`.
    let mut run = None;
    for (hop, pair) in route.cells.windows(2).enumerate() {
        let ((la, ra), (lb, rb)) = (pair[0], pair[1]);
        let ((xa, ya), (xb, yb)) = (origin(la, ra), origin(lb, rb));
        let (sx, sy, tx, ty) = (xa + NODE_W, ya + NODE_H / 2, xb, yb + NODE_H / 2);
        if hop > 0 {
            run = Some(sx);
        }
        if sy == ty {
            run = Some(tx);
            continue;
        }
        if let Some(x) = run.take() {
            let _ = write!(d, " H{x}");
        }
        let (control, end) = match lanes[hop] {
            Some(offset) => (sx as f64 + offset, sx as f64 + CURVE_END),
            None => ((sx + tx) as f64 / 2.0, tx as f64),
        };
        let (control, end) = (num(control), num(end));
        let _ = write!(d, " C{control} {sy} {control} {ty} {end} {ty}");
        run = Some(tx);
    }
    if let Some(x) = run {
        let _ = write!(d, " H{x}");
    }
    d
}

/// One path per drawn edge of the layout: the needs, then the link edges, each by source and
/// then target, whatever the order of the layout's edge lists. A cycle's closing edge
/// (`Edge::broken`) is not drawn, as in v1.2. The same input gives the same bytes.
pub fn paths(layout: &Layout) -> Vec<EdgePath> {
    let routes = routes(layout);
    let lanes = lanes(&routes);
    routes
        .iter()
        .zip(&lanes)
        .map(|(route, lanes)| EdgePath {
            from: route.from,
            to: route.to,
            d: path_data(route, lanes),
            dashed: route.dashed,
        })
        .collect()
}

/// What the SVG shows of a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DagNode<'a> {
    /// The layout's node.
    pub node: Node,
    /// The text on the node.
    pub caption: &'a str,
    /// The stage's status, for a stage node: the class of the node and of its outgoing edges.
    pub status: Option<StageStatus>,
    /// Where the node links to, if it does.
    pub href: Option<&'a str>,
    /// The row's `stage_key`: the value of `data-dag-node`, `data-dag-port` and of the ends of
    /// `data-dag-edge` when the graph is editable.
    pub key: Option<&'a str>,
    /// The accessible name of a link; the caption when `None`.
    pub name: Option<&'a str>,
    /// A second line of text under the caption.
    pub detail: Option<&'a str>,
    /// Classes besides the status class.
    pub class: &'a str,
}

impl<'a> DagNode<'a> {
    /// A node that shows `caption` and nothing else.
    pub fn new(node: Node, caption: &'a str) -> Self {
        Self {
            node,
            caption,
            status: None,
            href: None,
            key: None,
            name: None,
            detail: None,
            class: "",
        }
    }
}

/// The class of a stage status, as `s-in-progress`.
pub fn status_class(status: StageStatus) -> String {
    format!("s-{}", status.as_str().replace('_', "-"))
}

fn node_class(node: &DagNode<'_>) -> String {
    let status = node.status.map(status_class);
    [status.as_deref().unwrap_or(""), node.class]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

fn node_body(node: &DagNode<'_>, key: Option<&str>) -> Html {
    let class = node_class(node);
    let detail = node.detail.filter(|d| !d.is_empty());
    let y = if detail.is_some() { 15 } else { 23 };
    html! {
        @if let Some(href) = node.href {
            a href=(href) aria-label=(node.name.unwrap_or(node.caption)) class=(class) {
                title { (node.name.unwrap_or(node.caption)) }
                rect.tracker-hit y="-4" width="200" height="44" {}
                rect width="200" height="36" rx="6" {}
                svg width="196" height="36" {
                    text x="7" y=(y) { (node.caption) }
                    @if let Some(detail) = detail { text.tracker-detail x="7" y="30" { (detail) } }
                }
            }
        } @else {
            g class=[(!class.is_empty()).then_some(class)] {
                rect width="200" height="36" rx="6" {}
                text x="7" y="23" { (node.caption) }
            }
        }
        @if let Some(key) = key {
            circle.dag-port cx="200" cy="18" r="5" data-dag-port=(key) {}
        }
    }
}

/// The `<svg>` of the tracker and of the workflow graph; `editable` adds the `data-dag*` hooks
/// and the ports. Its arrowhead is the marker `arrow`: use [`svg_marked`] where a page holds
/// more than one graph.
pub fn svg(layout: &Layout, nodes: &[DagNode<'_>], editable: bool) -> Html {
    svg_marked(layout, nodes, editable, "arrow")
}

/// [`svg`] with the id of the arrowhead's `<marker>` (the tracker's is `arrow-` and the item id).
/// Draws nothing for a layout without nodes. A node of the layout with no entry in `nodes` is
/// not drawn, its lines are.
pub fn svg_marked(layout: &Layout, nodes: &[DagNode<'_>], editable: bool, marker: &str) -> Html {
    let Some((width, height)) = size(layout) else {
        return html! {};
    };
    let mut by_node = HashMap::new();
    for node in nodes {
        by_node.entry(node.node).or_insert(node);
    }
    let key = |node: Node| by_node.get(&node).and_then(|n| n.key).filter(|_| editable);
    let end = format!("url(#{marker})");
    html! {
        svg width=(width) height=(height) data-dag[editable] {
            defs { marker id=(marker) viewBox="0 0 10 10" refX="10" refY="5" markerWidth="6" markerHeight="6" orient="auto" { path d="M0 0L10 5L0 10z" {} } }
            @for edge in paths(layout) {
                @let class = if edge.dashed {
                    "tracker-edge relation-edge".to_owned()
                } else {
                    let status = by_node.get(&edge.from).and_then(|n| n.status).map(status_class);
                    format!("tracker-edge {}", status.unwrap_or_default()).trim_end().to_owned()
                };
                @let value = match (edge.dashed, key(edge.to), key(edge.from)) {
                    (false, Some(to), Some(from)) => Some(format!("{to}:{from}")),
                    _ => None,
                };
                path class=(class) d=(&edge.d) marker-end=(&end) data-dag-edge=[value] {}
            }
            @for (layer, column) in layout.layers.iter().enumerate() {
                @for (row, node) in column.iter().enumerate() {
                    @if let (false, Some(dag)) = (matches!(node, Node::Bend(_)), by_node.get(node)) {
                        @let (x, y) = origin(layer, row);
                        g transform={"translate(" (x) " " (y) ")"} data-dag-node=[key(*node)] {
                            (node_body(dag, key(*node)))
                        }
                    }
                }
            }
        }
    }
}
