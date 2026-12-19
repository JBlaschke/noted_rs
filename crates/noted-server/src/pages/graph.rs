use std::collections::HashMap;

use maud::{Html, html};

use noted_core::{
    ItemId, Stage, StageStatus, Todo,
    graph::{Layout, Node, TrackerLinks},
    work_state,
};

use super::dag::{self, DagNode};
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

struct Shown {
    node: Node,
    caption: String,
    detail: String,
    name: String,
    href: Option<String>,
    status: Option<StageStatus>,
    class: &'static str,
}

fn stage_shown(
    item: &ItemId,
    node: Node,
    stage: &Stage,
    current: bool,
    waits: &[&Stage],
) -> Shown {
    let glyph = match stage.status {
        StageStatus::NotStarted => "○",
        StageStatus::InProgress => "◐",
        StageStatus::Done => "●",
        StageStatus::Blocked => "⊘",
        StageStatus::Skipped => "⊖",
    };
    let mut name = format!("{} — {}", stage.name, stage_words(stage.status));
    if !waits.is_empty() {
        name.push_str(", waiting for ");
        name.push_str(
            &waits
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    Shown {
        node,
        caption: format!("{glyph} {}", shorten(&stage.name, 24)),
        detail: String::new(),
        name,
        href: Some(stage_url(item, &stage.id)),
        status: Some(stage.status),
        class: match (current, waits.is_empty()) {
            (true, true) => "current",
            (true, false) => "current waiting",
            (false, true) => "",
            (false, false) => "waiting",
        },
    }
}

fn diagram(item: &ItemId, todo: &Todo, layout: &Layout, relations: &HashMap<Node, Link>) -> Html {
    let marker = format!("arrow-{item}");
    let current = todo.next_stage();
    let shown: Vec<Shown> = layout
        .layers
        .iter()
        .flatten()
        .filter_map(|&node| match node {
            Node::Bend(_) => None,
            Node::Stage(i) => {
                let stage = todo.stages.get(i)?;
                let waits = noted_core::graph::waiting_for(todo, &stage.id);
                let current = current.is_some_and(|s| std::ptr::eq(s, stage));
                Some(stage_shown(item, node, stage, current, &waits))
            }
            Node::Here => Some(Shown {
                node,
                caption: "This todo".to_owned(),
                detail: String::new(),
                name: String::new(),
                href: None,
                status: None,
                class: "",
            }),
            _ => relations.get(&node).map(|link| Shown {
                node,
                caption: link.caption.clone(),
                detail: link.detail.clone(),
                name: link.name.clone(),
                href: Some(link.href.clone()),
                status: None,
                class: "relation-node",
            }),
        })
        .collect();
    let nodes: Vec<DagNode<'_>> = shown
        .iter()
        .map(|s| DagNode {
            node: s.node,
            caption: &s.caption,
            status: s.status,
            href: s.href.as_deref(),
            key: None,
            name: s.href.is_some().then_some(s.name.as_str()),
            detail: Some(s.detail.as_str()),
            class: s.class,
        })
        .collect();
    let drawing = dag::svg_marked(layout, &nodes, false, &marker);
    if drawing.clone().into_string().is_empty() {
        return html! {};
    }
    html! {
        p.tracker-hint id={"tracker-hint-" (item)} { "Scroll sideways or use the arrow keys to explore the tracker." }
        div.tracker-scroll role="region" aria-label="Stage tracker" aria-describedby={"tracker-hint-" (item)} tabindex="0" { (drawing) }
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
