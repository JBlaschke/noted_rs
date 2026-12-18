// Stub of WP-131: WP-133 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]
//! The graph's connectors and its SVG, one function for the item page's tracker and the
//! workflow editor's graph (§10.3 "Connectors"). Pure: the same layout gives the same bytes.

use maud::Html;
use noted_core::StageStatus;
use noted_core::graph::{Layout, Node};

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

/// One path per edge of the layout; the same input gives the same bytes.
pub fn paths(layout: &Layout) -> Vec<EdgePath> {
    todo!("WP-133")
}

/// What the SVG shows of a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DagNode<'a> {
    /// The layout's node.
    pub node: Node,
    /// The text on the node.
    pub caption: &'a str,
    /// The stage's status, for a stage node.
    pub status: Option<StageStatus>,
    /// Where the node links to, if it does.
    pub href: Option<&'a str>,
}

/// The `<svg>` of the tracker and of the workflow graph; `editable` adds the `data-dag*` hooks
/// and the ports.
pub fn svg(layout: &Layout, nodes: &[DagNode<'_>], editable: bool) -> Html {
    todo!("WP-133")
}
