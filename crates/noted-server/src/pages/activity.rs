//! The item's activity timeline, grouped in the server's time zone.

use super::layout;
use maud::{Html, html};
use noted_core::{
    Index, Item, Kind, StageStatus, TodoState,
    events::{Event, EventKind},
    label::LabelDef,
};
use std::{cmp::Reverse, collections::BTreeMap, mem::discriminant, ops::Range};

struct Row<'a> {
    event: &'a Event,
    local: jiff::civil::DateTime,
    consequence: Option<&'static str>,
    log_span: Range<usize>,
}

#[derive(Default)]
struct Transitions {
    stages: Vec<usize>,
    states: Vec<usize>,
}

// Only crossings of the finished/unfinished boundary can change the derived todo state.
fn stage_pairs(events: &[Event]) -> Vec<Option<usize>> {
    let mut transitions = BTreeMap::<_, Transitions>::new();
    for (i, event) in events.iter().enumerate() {
        let finished = match event.kind {
            EventKind::Stage { from, to, .. } if from.is_finished() != to.is_finished() => {
                to.is_finished()
            }
            EventKind::State {
                from: TodoState::Open,
                to: TodoState::Done,
            } => true,
            EventKind::State {
                from: TodoState::Done,
                to: TodoState::Open,
            } => false,
            _ => continue,
        };
        let candidates = transitions
            .entry((event.at, &event.actor, finished))
            .or_default();
        if matches!(event.kind, EventKind::Stage { .. }) {
            candidates.stages.push(i);
        } else {
            candidates.states.push(i);
        }
    }
    let mut pairs = vec![None; events.len()];
    for candidates in transitions.values() {
        let mut stages = candidates.stages.as_slice();
        let mut states = candidates.states.as_slice();
        while !stages.is_empty() && !states.is_empty() {
            // Match in log order. When one side has extra records, prefer the
            // writer's stage-then-state order without taking a later pair's record.
            while stages.len() > states.len() && stages[1] < states[0] {
                stages = &stages[1..];
            }
            while states.len() > stages.len() && states[0] < stages[0] {
                states = &states[1..];
            }
            let (stage, state) = (stages[0], states[0]);
            pairs[stage] = Some(state);
            pairs[state] = Some(stage);
            stages = &stages[1..];
            states = &states[1..];
        }
    }
    pairs
}

fn log_rows<'a>(events: &'a [Event], now: &jiff::ZonedDateTime) -> Vec<Row<'a>> {
    let mut rows = Vec::new();
    for (i, pair) in stage_pairs(events).into_iter().enumerate() {
        let event = &events[i];
        let mut log_span = i..i + 1;
        let mut consequence = None;
        if let Some(partner) = pair {
            let EventKind::State { from, to } = events[partner].kind else {
                continue;
            };
            consequence = Some(state_sentence(from, to));
            // An adjacent consequence is part of its stage row. A distant one must
            // not join unrelated runs on either side of its original log position.
            if i.abs_diff(partner) == 1 {
                log_span = i.min(partner)..i.max(partner) + 1;
            }
        }
        rows.push(Row {
            event,
            local: now.time_zone().to_datetime(event.at),
            consequence,
            log_span,
        });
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
                    a href={"#resource-" (resource)} { (r.title.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(&r.url)) }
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
    let mut rows = log_rows(events, now);
    let mut groups: Vec<_> = rows
        .chunk_by_mut(|a, b| {
            a.log_span.end == b.log_span.start
                && a.local.date() == b.local.date()
                && a.event.actor == b.event.actor
                && discriminant(&a.event.kind) == discriminant(&b.event.kind)
        })
        .collect();
    // Identify runs in log order before sorting either the disclosures or their contents.
    for group in &mut groups {
        group.sort_by_key(|r| Reverse((r.event.at, r.log_span.start)));
    }
    groups.sort_by_key(|group| {
        let r = &group[0];
        Reverse((r.local.date(), r.event.at, r.log_span.start))
    });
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
        div data-activity-list { @for day in groups.chunk_by(|a,b| a[0].local.date() == b[0].local.date()) {
            @let date = day[0][0].local.date();
            h3 { @if date == now.date() { "Today" } @else if Some(date) == now.date().yesterday().ok() { "Yesterday" }
                @else { (date.strftime("%A %-d %B %Y")) } }
            ol { @for group in day {
                li.event { (entry(&group[0], group.len()-1))
                    @if group.len() > 1 { details { summary { "Earlier events" } ol {
                        @for row in &group[1..] { li.event { (entry(row, 0)) } }
                    } } }
                }
            } }
        } }
    } }
}
