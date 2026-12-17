//! The item's activity timeline, grouped in the server's time zone.

use super::layout;
use maud::{Html, html};
use noted_core::{
    Index, Item, Kind, StageStatus, TodoState,
    events::{Event, EventKind},
    label::LabelDef,
};
use std::collections::{BTreeMap, BTreeSet};

struct Row<'a> {
    event: &'a Event,
    local: jiff::civil::DateTime,
    consequence: Option<&'static str>,
}

// A stage edit logs its derived state separately. Pair at most one such record with
// each stage at the same instant, even if the log was merged in a different order.
fn rows<'a>(events: &'a [Event], now: &jiff::ZonedDateTime) -> Vec<Row<'a>> {
    let mut sorted: Vec<_> = events.iter().rev().collect();
    sorted.sort_by_key(|event| std::cmp::Reverse(event.at));
    let mut rows = Vec::with_capacity(sorted.len());
    for instant in sorted.chunk_by(|a, b| a.at == b.at) {
        let mut stages = BTreeMap::<_, BTreeSet<usize>>::new();
        for (i, event) in instant.iter().enumerate() {
            if matches!(event.kind, EventKind::Stage { .. }) {
                stages.entry(&event.actor).or_default().insert(i);
            }
        }
        let mut folded = vec![false; instant.len()];
        let mut consequences = vec![None; instant.len()];
        for (i, event) in instant.iter().enumerate() {
            // The shared write path appends the derived state after its stage. In
            // newest-first order that stage is the next one, unless a merge reordered it.
            if let EventKind::State { from, to } = event.kind
                && let Some(candidates) = stages.get_mut(&event.actor)
                && let Some(&stage) = candidates.range(i..).next().or_else(|| candidates.last())
            {
                candidates.remove(&stage);
                folded[i] = true;
                consequences[stage] = Some(state_sentence(from, to));
            }
        }
        for (i, &event) in instant.iter().enumerate() {
            if !folded[i] {
                rows.push(Row {
                    event,
                    local: now.time_zone().to_datetime(event.at),
                    consequence: consequences[i],
                });
            }
        }
    }
    rows
}

fn state_sentence(from: TodoState, to: TodoState) -> &'static str {
    match (from, to) {
        (_, TodoState::Cancelled) => "cancelled the todo",
        (TodoState::Cancelled, _) | (_, TodoState::Open) => "reopened the todo",
        (_, TodoState::Done) => "finished the todo",
    }
}

fn pill_list(names: &[String], defs: &BTreeMap<String, LabelDef>) -> Html {
    html! { @for (i, name) in names.iter().enumerate() {
        @if i > 0 { @if i + 1 == names.len() { " and " } @else { ", " } }
        (layout::linked_label(name, defs.get(name)))
    } }
}

fn sentence(
    kind: &EventKind,
    item: &Item,
    index: &Index,
    defs: &BTreeMap<String, LabelDef>,
) -> (&'static str, Html) {
    match kind {
        EventKind::Created => (
            "+",
            html! { @if item.kind == Kind::Todo { "created this todo" } @else { "created this note" } },
        ),
        EventKind::State { from, to } => ("●", html! { (state_sentence(*from, *to)) }),
        EventKind::Stage { stage, to, .. } => {
            let (verb, suffix) = match to {
                StageStatus::Done => ("marked", " done"),
                StageStatus::Blocked => ("marked", " blocked"),
                StageStatus::InProgress => ("started", ""),
                StageStatus::Skipped => ("skipped", ""),
                StageStatus::NotStarted => ("reset", ""),
            };
            (
                "✓",
                html! { (verb) " " @if let Some(target) = item.todo.as_ref().and_then(|t| t.stage(stage)) {
                    a href={"#stage-" (stage)} { (&target.name) }
                } @else { "a removed stage" } (suffix) },
            )
        }
        EventKind::Moved { parent } => (
            "↳",
            html! {
                @if let Some(id) = parent { "moved it under " @if let Some(entry) = index.get(id) { (layout::item_ref(index, entry)) } @else { (id) } }
                @else { "moved it to the top level" }
            },
        ),
        EventKind::Archived { resource } => (
            "↓",
            html! { "archived "
                @if let Some(r) = item.resources.iter().find(|r| r.id == *resource) {
                    a href={"#resource-" (resource)} { (r.title.as_deref().unwrap_or(&r.url)) }
                } @else { "a removed resource" }
            },
        ),
        EventKind::Comment { .. } => ("✎", html! { "commented" }),
        EventKind::Labels { added, removed } => (
            "#",
            html! {
                @if !added.is_empty() { "added " (pill_list(added, defs)) }
                @if !removed.is_empty() { @if !added.is_empty() { ", " } "removed " (pill_list(removed, defs)) }
            },
        ),
    }
}

/// Timeline for the loaded item.
pub fn timeline(
    item: &Item,
    events: &[Event],
    index: &Index,
    labels: &BTreeMap<String, LabelDef>,
    now: &jiff::ZonedDateTime,
) -> maud::Html {
    let rows = rows(events, now);
    let entry = |row: &Row<'_>, more: usize| {
        let (icon, words) = sentence(&row.event.kind, item, index, labels);
        html! {
            span.event-icon aria-hidden="true" { (icon) } strong { (&row.event.actor) } " " (words)
            @if let Some(words) = row.consequence { ", which " (words) }
            @if more > 0 { " and " (more) " more" }
            " " time datetime=(row.event.at) { (row.local.strftime("%H:%M")) }
            @if let EventKind::Comment { text } = &row.event.kind { p.event-comment { (text) } }
        }
    };
    html! { section.timeline.card {
        h2 data-activity-count { "Activity · " (events.len()) }
        div data-activity-list { @for day in rows.chunk_by(|a,b| a.local.date() == b.local.date()) {
            @let date = day[0].local.date();
            h3 { @if date == now.date() { "Today" } @else if Some(date) == now.date().yesterday().ok() { "Yesterday" }
                @else { (date.strftime("%A %-d %B %Y")) } }
            ol { @for group in day.chunk_by(|a,b| a.event.actor == b.event.actor && std::mem::discriminant(&a.event.kind) == std::mem::discriminant(&b.event.kind)) {
                li.event { (entry(&group[0], group.len()-1))
                    @if group.len() > 1 { details { summary { "Earlier events" } ol {
                        @for row in &group[1..] { li.event { (entry(row, 0)) } }
                    } } }
                }
            } }
        } }
    } }
}
