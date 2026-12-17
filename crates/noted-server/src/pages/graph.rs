use std::collections::HashMap;
use std::fmt::Write;

use maud::{Html, html};

use noted_core::{
    ItemId, Stage, StageStatus, Todo,
    graph::{Edge, Layout, Node, TrackerLinks},
    work_state,
};

use super::layout::{stage_words, state_words};

pub(super) fn stage_url(item: &ItemId, stage: &str) -> String {
    format!("/items/{item}?stage={stage}#stage-{stage}")
}

fn shorten(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    text.chars().take(width - 1).chain(['…']).collect()
}

struct Link {
    href: String,
    name: String,
    caption: String,
    detail: String,
}

fn relation(item: &ItemId, links: &TrackerLinks<'_>, node: Node) -> Option<Link> {
    let (prefix, entry) = match node {
        Node::Parent => ("Parent", links.parent?),
        Node::Child(i) => ("Child", *links.children.get(i)?),
        Node::MoreChildren(n) => {
            let name = format!("+{n} more children");
            return Some(Link {
                href: format!("/items/{item}#child-items"),
                caption: name.clone(),
                name,
                detail: String::new(),
            });
        }
        _ => return None,
    };
    let detail = format!(
        "{} {}/{}",
        state_words(work_state(entry)?),
        entry.progress.done,
        entry.progress.total
    );
    Some(Link {
        href: format!("/items/{}", entry.id),
        name: format!("{prefix}: {} — {detail}", entry.title),
        caption: shorten(&format!("{prefix}: {}", entry.title), 24),
        detail,
    })
}

fn status_class(status: StageStatus) -> String {
    format!("s-{}", status.as_str().replace('_', "-"))
}

fn node_label(link: &Link, class: &str) -> Html {
    html! { a href=(&link.href) aria-label=(&link.name) class=(class) {
        title { (&link.name) }
        rect.tracker-hit y="-4" width="200" height="44" {}
        rect width="200" height="36" rx="6" {}
        svg width="196" height="36" {
            text x="7" y=(if link.detail.is_empty() {23} else {15}) { (&link.caption) }
            @if !link.detail.is_empty() { text.tracker-detail x="7" y="30" { (&link.detail) } }
        }
    } }
}

fn coordinates(layer: usize, row: usize) -> (usize, usize) {
    (2 + layer * 248, 4 + row * 52)
}

fn stage_node(item: &ItemId, stage: &Stage, current: bool, waits: &[&Stage]) -> Html {
    let glyph = match stage.status {
        StageStatus::NotStarted => "○",
        StageStatus::InProgress => "◐",
        StageStatus::Done => "●",
        StageStatus::Blocked => "⊘",
        StageStatus::Skipped => "⊖",
    };
    let mut class = status_class(stage.status);
    if current {
        class.push_str(" current");
    }
    let mut name = format!("{} — {}", stage.name, stage_words(stage.status));
    if !waits.is_empty() {
        class.push_str(" waiting");
        name.push_str(", waiting for ");
        name.push_str(
            &waits
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    let link = Link {
        href: stage_url(item, &stage.id),
        name,
        caption: format!("{glyph} {}", shorten(&stage.name, 24)),
        detail: String::new(),
    };
    node_label(&link, &class)
}

fn need_path(edge: &Edge, positions: &HashMap<Node, (usize, usize)>) -> String {
    let (x, y) = positions[&Node::Stage(edge.from)];
    let mut path = format!("M{} {}", x + 200, y + 18);
    for &(layer, row) in &edge.bends {
        let (x, y) = coordinates(layer, row);
        let _ = write!(path, " L{} {}", x + 100, y + 18);
    }
    let (x, y) = positions[&Node::Stage(edge.to)];
    let _ = write!(path, " L{x} {}", y + 18);
    path
}

fn diagram(item: &ItemId, todo: &Todo, layout: &Layout, relations: &HashMap<Node, Link>) -> Html {
    let marker = format!("arrow-{item}");
    let end = format!("url(#{marker})");
    let positions: HashMap<_, _> = layout
        .layers
        .iter()
        .enumerate()
        .flat_map(|(layer, nodes)| {
            nodes
                .iter()
                .enumerate()
                .map(move |(row, node)| (*node, coordinates(layer, row)))
        })
        .collect();
    let current = todo.next_stage();
    let Some(rows) = layout.layers.iter().map(Vec::len).max().filter(|n| *n > 0) else {
        return html! {};
    };
    html! {
        p.tracker-hint id={"tracker-hint-" (item)} { "Scroll sideways or use the arrow keys to explore the tracker." }
        div.tracker-scroll role="region" aria-label="Stage tracker" aria-describedby={"tracker-hint-" (item)} tabindex="0" {
            svg width=(layout.layers.len()*248-44) height=(rows*52-8) {
                defs { marker id=(&marker) viewBox="0 0 10 10" refX="10" refY="5" markerWidth="6" markerHeight="6" orient="auto" { path d="M0 0L10 5L0 10z" {} } }
                @for edge in layout.edges.iter().filter(|e| !e.broken) {
                    path class={"tracker-edge " (status_class(todo.stages[edge.from].status))}
                        d=(need_path(edge,&positions)) marker-end=(&end) {}
                }
                @for (from,to) in &layout.link_edges {
                    @let (x,y) = positions[from]; @let (tx,ty) = positions[to];
                    path.tracker-edge.relation-edge d={ "M" (x+200) " " (y+18) " L" (tx) " " (ty+18) } marker-end=(&end) {}
                }
                @for nodes in &layout.layers { @for node in nodes {
                    @let (x,y) = positions[node];
                    @if !matches!(node, Node::Bend(_)) { g transform={"translate(" (x) " " (y) ")"} {
                        @if let Node::Stage(i) = *node {
                            @let stage = &todo.stages[i];
                            (stage_node(item,stage,current.is_some_and(|s| std::ptr::eq(s,stage)),&noted_core::graph::waiting_for(todo,&stage.id)))
                        } @else if let Some(link) = relations.get(node) { (node_label(link,"relation-node")) }
                        @else { rect width="200" height="36" rx="6" {} text x="7" y="23" { "This todo" } }
                    } }
                } }
            }
        }
        @for edge in layout.edges.iter().filter(|e| e.broken) { p.tracker-hint { "Cycle: " (&todo.stages[edge.to].name) " needs " (&todo.stages[edge.from].name) } }
    }
}
/// Renders the tracker links even when the full stage layout exceeds its bound.
pub fn tracker(
    item: &ItemId,
    todo: &Todo,
    links: &TrackerLinks<'_>,
    layout: Option<&Layout>,
) -> maud::Html {
    let hidden = links.child_count - links.children.len();
    let order = (0..links.children.len())
        .map(Node::Child)
        .chain((hidden > 0).then_some(Node::MoreChildren(hidden)))
        .chain(links.parent.map(|_| Node::Parent));
    let relations: HashMap<_, _> = order
        .clone()
        .filter_map(|node| Some((node, relation(item, links, node)?)))
        .collect();
    html! {
        @if let Some(layout) = layout { (diagram(item,todo,layout,&relations)) }
        @else { p { "Too many dependencies to draw; the list shows them all." } }
        @if !relations.is_empty() { ul.tracker-links { @for node in order { @if let Some(link) = relations.get(&node) { li { a href=(&link.href) { (&link.name) } } } } } }
    }
}
