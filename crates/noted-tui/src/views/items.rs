//! The Items view (§9, D40): the filter line, the list built by `Index::items` and the preview.
//!
//! It replaces the Tree, Todos and Search views. `handle` and `draw` follow the rules at the top
//! of `crate::app`. The rows come from `Shared::index.items`; the view decides nothing about a
//! filter and keeps only what the run needs: the expanded branches, the selection and the focus.

use std::collections::{BTreeMap, HashSet, VecDeque};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use noted_core::limits::MAX_ITEM_ROWS;
use noted_core::ops::{DeleteMode, ItemPatch, NewItem, Placement};
use noted_core::{
    Entry, Expect, Hash, ItemFilter, ItemId, ItemRow, ItemSort, ItemState, Kind, Preset,
    StageStatus, Todo, TodoState, WorkState, graph::TrackerLinks, index::title_match_positions,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use tui_input::{Input, InputRequest};
use unicode_width::UnicodeWidthStr;

use super::board::Draft;
use crate::app::{
    Effect, ItemDetail, ItemLoaded, Message, Msg, ObservedIndex, OpRequest, SizeClass, State,
    ViewId,
};
use crate::keymap::{self, Action};
use crate::theme::Theme;
use crate::widgets::{
    graph::draw_graph_with,
    markdown,
    panel::Panel,
    progress,
    prompt::{Answer, Prompt},
};

const ITEMS: ViewId = ViewId::Items;
/// The Tree's rule of v1.2: a compact frame shows the preview from this width.
const PREVIEW_FROM: u16 = 70;
/// UI-8: a compact flat list shows the selected row's details below it under this width.
const DETAILS_BELOW: u16 = 80;
/// The columns after the title appear only while the title keeps this many columns.
const TITLE_MIN: usize = 24;
/// The preview of a wide frame is at least this wide.
const PREVIEW_MIN: u16 = 40;
/// The width below which the preview's graph no longer shortens a stage name.
const PREVIEW_NAME_FLOOR: usize = 12;
/// Gap between two columns of a wide row.
const GAP: usize = 2;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Which panel takes the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Focus {
    /// The filter line: every printable character is text.
    Filter,
    /// The list.
    #[default]
    List,
    /// The preview: the movement keys scroll it, every other key acts on the selected item.
    Preview,
}

/// How the view is entered from the global keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    /// `1`: the filter as it was.
    Items,
    /// `2`: the Todos preset (`kind:todo state:open sort:due`).
    Todos,
    /// `/`: the filter line focused.
    Filter,
}

#[derive(Debug, Clone)]
enum Pending {
    Create(ObservedIndex, NewItem),
    Workflow(ObservedIndex, NewItem, Vec<String>),
    Rename(ItemId, Hash),
    Move(ObservedIndex, ItemId, Vec<Option<ItemId>>),
    Delete(ObservedIndex, ItemId),
    Links(Vec<Effect>),
    Cancel(ItemId, Hash, bool),
    Stage(ItemId, Hash, String),
}

/// A stage tick waiting for the item to be read (the version drawn is the one it is made on).
#[derive(Debug, Clone)]
struct Tick {
    hash: Hash,
    submitted: bool,
}

/// The filter, the expanded branches, the selection, the preview and the prompt in flight.
#[derive(Debug, Clone, Default)]
pub struct ItemsState {
    filter: ItemFilter,
    line: Input,
    expanded: HashSet<ItemId>,
    selected: Option<ItemId>,
    scroll: usize,
    focus: Focus,
    detail: Option<ItemDetail>,
    loading: Option<(ItemId, Hash)>,
    pending: Option<Pending>,
    ticks: BTreeMap<ItemId, Tick>,
    status_lookup: Option<(ItemId, Hash)>,
    failed: VecDeque<Draft<Pending>>,
}

impl ItemsState {
    pub(crate) const READY: bool = true;

    /// The filter the list shows.
    pub fn filter(&self) -> &ItemFilter {
        &self.filter
    }

    /// The text of the filter line.
    pub fn line(&self) -> &str {
        self.line.value()
    }

    /// The panel that takes the keys.
    pub fn focus(&self) -> Focus {
        self.focus
    }

    /// The selected item, when it has been chosen.
    pub fn selected(&self) -> Option<ItemId> {
        self.selected
    }

    /// The branches that are open; every other branch starts folded, as the Tree's did.
    pub fn expanded(&self) -> &HashSet<ItemId> {
        &self.expanded
    }

    /// The first line of the preview that is shown.
    pub fn scroll(&self) -> usize {
        self.scroll
    }
}

/// Prepares the view for the way `1`, `2` and `/` enter it; the caller then makes it the current
/// view. The effects read the item that the preview shows.
pub fn show(state: &mut State, via: Via) -> Vec<Effect> {
    match via {
        Via::Items => {
            state.items.focus = Focus::List;
            sync_detail(state)
        }
        Via::Todos => {
            state.items.focus = Focus::List;
            refilter(state, ItemFilter::preset(Preset::OpenTodos), true)
        }
        Via::Filter => {
            state.items.focus = Focus::Filter;
            sync_detail(state)
        }
    }
}

/// Whether the filter line takes every printable character.
pub fn typing(state: &State) -> bool {
    state.view == ITEMS && state.items.focus == Focus::Filter
}

/// What the status line says: `Items`, and the filter's words when it is not the default.
pub fn location(state: &State) -> String {
    let words = state.items.filter.to_words();
    if words.is_empty() {
        "Items".to_owned()
    } else {
        format!("Items{}{words}", state.shared.theme.separator())
    }
}

/// A row of the list as drawn: the folds applied, the fold marker decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Visible {
    pub(crate) id: ItemId,
    pub(crate) depth: usize,
    pub(crate) matched: bool,
    pub(crate) open: bool,
    pub(crate) lost: bool,
    /// `None` for a row without rows below it; `Some(true)` for an open branch.
    pub(crate) fold: Option<bool>,
}

/// Applies the folds to the rows of `Index::items`: a branch is open when it is in `expanded` or
/// holds a match (`open`); the rows below a folded branch are dropped.
pub(crate) fn visible(rows: &[ItemRow], expanded: &HashSet<ItemId>) -> Vec<Visible> {
    let mut out = Vec::with_capacity(rows.len());
    let mut hidden: Option<usize> = None;
    for (at, row) in rows.iter().enumerate() {
        if let Some(depth) = hidden {
            if row.depth > depth {
                continue;
            }
            hidden = None;
        }
        let below = rows.get(at + 1).is_some_and(|next| next.depth > row.depth);
        let fold = below.then(|| row.open || expanded.contains(&row.id));
        if fold == Some(false) {
            hidden = Some(row.depth);
        }
        out.push(Visible {
            id: row.id,
            depth: row.depth,
            matched: row.matched,
            open: row.open,
            lost: row.lost,
            fold,
        });
    }
    out
}

/// Whether the rows of a filter are a flat list (every sort but the tree).
pub(crate) fn is_flat(filter: &ItemFilter) -> bool {
    match filter.sort {
        ItemSort::Tree => false,
        ItemSort::Best => filter.text.as_deref().is_some_and(|t| !t.trim().is_empty()),
        _ => true,
    }
}

fn has_text(filter: &ItemFilter) -> bool {
    filter.text.as_deref().is_some_and(|t| !t.trim().is_empty())
}

/// The rows the view draws and the one that is selected.
struct Listing {
    rows: Vec<Visible>,
    matches: usize,
    total: usize,
    truncated: bool,
    at: usize,
}

impl Listing {
    fn new(state: &State) -> Listing {
        let found =
            state
                .shared
                .index
                .items(&state.items.filter, state.shared.today(), MAX_ITEM_ROWS);
        let rows = visible(&found.rows, &state.items.expanded);
        let at = state
            .items
            .selected
            .and_then(|id| rows.iter().position(|row| row.id == id))
            .unwrap_or(0);
        Listing {
            rows,
            matches: found.matches,
            total: found.total,
            truncated: found.truncated,
            at,
        }
    }

    fn id(&self) -> Option<ItemId> {
        self.rows.get(self.at).map(|row| row.id)
    }

    fn row(&self) -> Option<&Visible> {
        self.rows.get(self.at)
    }

    /// The first matching row, else the first row.
    fn first(&self) -> Option<ItemId> {
        self.rows
            .iter()
            .find(|row| row.matched)
            .or(self.rows.first())
            .map(|row| row.id)
    }

    /// The nearest row above the selected one that is less deeply indented.
    fn parent(&self) -> Option<ItemId> {
        let depth = self.row()?.depth;
        self.rows[..self.at]
            .iter()
            .rev()
            .find(|row| row.depth < depth)
            .map(|row| row.id)
    }
}

fn current(state: &State) -> Option<ItemId> {
    Listing::new(state).id()
}

fn op(request: OpRequest) -> Effect {
    Effect::Op {
        owner: ITEMS,
        request: Box::new(request),
    }
}

fn stage_op(id: ItemId, hash: Hash, stage: String, status: StageStatus) -> Effect {
    op(OpRequest::SetStage {
        id,
        expect: Expect::Hash(hash),
        stage,
        status,
    })
}

/// Reads the selected item again when the preview does not hold its current version.
fn sync_detail(state: &mut State) -> Vec<Effect> {
    let Some(id) = current(state) else {
        state.items.detail = None;
        state.items.loading = None;
        return vec![];
    };
    let Some(hash) = state.shared.index.get(&id).map(|entry| entry.hash) else {
        return vec![];
    };
    let items = &mut state.items;
    if items
        .detail
        .as_ref()
        .is_some_and(|d| d.item.id == id && d.hash == hash)
    {
        return vec![];
    }
    items.detail = None;
    if items.loading == Some((id, hash)) {
        return vec![];
    }
    items.loading = Some((id, hash));
    vec![Effect::LoadItem(id)]
}

fn select(state: &mut State, id: Option<ItemId>) -> Vec<Effect> {
    if state.items.selected != id {
        state.items.scroll = 0;
    }
    state.items.selected = id;
    if let Some(id) = id
        && !is_flat(&state.items.filter)
    {
        // Whatever is selected is shown.
        state
            .items
            .expanded
            .extend(state.shared.index.ancestors(&id));
    }
    sync_detail(state)
}

/// Changes the filter. The line shows the canonical words when `canonical`; the selection stays
/// when the list still shows it (and no new text was typed), else it is the first match.
fn refilter(state: &mut State, filter: ItemFilter, canonical: bool) -> Vec<Effect> {
    let text_changed = state.items.filter.text != filter.text && has_text(&filter);
    state.items.filter = filter;
    if canonical {
        state.items.line = Input::new(state.items.filter.to_words());
    }
    let listing = Listing::new(state);
    let keeps = state
        .items
        .selected
        .is_some_and(|id| listing.rows.iter().any(|row| row.id == id));
    let id = if keeps && !text_changed {
        state.items.selected
    } else {
        listing.first()
    };
    select(state, id)
}

/// Reacts to keys, prompt answers and store snapshots without doing I/O. For a `Msg::Key`,
/// `None` means the view has no use for the key and the global keys apply.
pub fn handle(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    let effects = handle_message(state, msg);
    leave_hidden_preview(state);
    if state.view == ITEMS
        && state.prompt.is_none()
        && let Some(draft) = state.items.failed.pop_front()
    {
        state.items.pending = Some(draft.pending);
        state.prompt = Some(draft.prompt);
    }
    effects
}

/// The focus goes back to the list when the preview that had it is not drawn (a smaller
/// terminal, or a filter that leaves no row in a compact frame), so that `offers` and the keys
/// speak of the panel the user sees.
fn leave_hidden_preview(state: &mut State) {
    if state.items.focus == Focus::Preview && !preview_shown(state) {
        state.items.focus = Focus::List;
    }
}

fn handle_message(state: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    match msg {
        Msg::Key(key) => key_pressed(state, *key),
        Msg::Paste(text) if typing(state) => Some(paste(state, text)),
        Msg::Reloaded(_) => Some(reloaded(state)),
        Msg::ItemLoaded(reply) => Some(item_loaded(state, reply)),
        Msg::OpDone(done) if done.owner == ITEMS => {
            match &done.result {
                Ok(result) => {
                    if let Some(id) = result.created {
                        state.items.selected = Some(id);
                        state.items.scroll = 0;
                    }
                }
                Err(_) => failed(state, &done.request),
            }
            Some(vec![])
        }
        Msg::Go(_) | Msg::OpenItem(_) | Msg::Back | Msg::Quit => {
            state.items.status_lookup = None;
            None
        }
        Msg::PromptDone {
            tag: "tag",
            answer,
            owner: ITEMS,
        } => {
            let Answer::Text(text) = answer else {
                return Some(vec![]);
            };
            let words: Vec<String> = text
                .split_whitespace()
                .map(|label| format!("#{}", label.trim_start_matches('#')))
                .collect();
            let labels = ItemFilter::from_words(&words.join(" ")).labels;
            let filter = ItemFilter {
                labels,
                ..state.items.filter.clone()
            };
            Some(refilter(state, filter, true))
        }
        Msg::PromptDone {
            answer,
            owner: ITEMS,
            ..
        } => Some(answer_prompt(state, answer)),
        _ => None,
    }
}

fn reloaded(state: &mut State) -> Vec<Effect> {
    let index = state.shared.index.clone();
    let items = &mut state.items;
    items.expanded.retain(|id| index.get(id).is_some());
    items.selected = items.selected.filter(|id| index.get(id).is_some());
    let current = |id: &ItemId, hash: Hash| index.get(id).is_some_and(|entry| entry.hash == hash);
    items.ticks.retain(|id, tick| current(id, tick.hash));
    items.status_lookup = items.status_lookup.filter(|(id, hash)| current(id, *hash));
    let id = state.items.selected.or_else(|| Listing::new(state).id());
    select(state, id)
}

fn item_loaded(state: &mut State, reply: &ItemLoaded) -> Vec<Effect> {
    let mut effects = vec![];
    if Some(reply.id) == current(state) {
        let index = state.shared.index.clone();
        let items = &mut state.items;
        if items.loading.is_some_and(|(id, _)| id == reply.id) {
            items.loading = None;
        }
        items.detail = reply
            .result
            .as_ref()
            .ok()
            .filter(|d| index.get(&reply.id).is_some_and(|e| e.hash == d.hash))
            .cloned();
        if let Err(error) = &reply.result {
            state.shared.message = Some(Message::error(error));
        }
    }
    effects.extend(stage_loaded(state, reply));
    effects
}

/// A reply that a tick or a status choice waited for.
fn stage_loaded(state: &mut State, reply: &ItemLoaded) -> Vec<Effect> {
    let id = reply.id;
    let items = &mut state.items;
    let tick_hash = items
        .ticks
        .get(&id)
        .filter(|tick| !tick.submitted)
        .map(|tick| tick.hash);
    let status = items.status_lookup.filter(|(target, _)| *target == id);
    let Some(hash) = tick_hash.or(status.map(|(_, hash)| hash)) else {
        return vec![];
    };
    let detail = match &reply.result {
        Ok(detail) if detail.hash == hash && detail.item.id == id => detail,
        Ok(_) => {
            // Replies are broadcast without request IDs. An old version must not consume a
            // newer request; the reload drops observations no longer current.
            state.shared.message = Some(Message::error("item changed; refreshing"));
            return vec![Effect::Reload];
        }
        Err(error) => {
            if tick_hash.is_some() {
                items.ticks.remove(&id);
            }
            if status.is_some() {
                items.status_lookup = None;
            }
            state.shared.message = Some(Message::error(error));
            return vec![Effect::Reload];
        }
    };
    if status.is_some() {
        items.status_lookup = None;
    }
    if tick_hash.is_some() {
        items.ticks.remove(&id);
    }
    let Some(todo) = detail.item.todo.as_ref() else {
        return vec![];
    };
    let mut effects = vec![];
    if tick_hash.is_some()
        && todo.derived_state() != TodoState::Cancelled
        && let Some(stage) = todo.next_stage()
    {
        items.ticks.insert(
            id,
            Tick {
                hash,
                submitted: true,
            },
        );
        effects.push(stage_op(id, hash, stage.id.clone(), StageStatus::Done));
    }
    if status == Some((id, hash))
        && items.selected == Some(id)
        && state.view == ITEMS
        && state.prompt.is_none()
        && let Some(stage) = todo.next_stage().or_else(|| todo.stages.last())
    {
        items.pending = Some(Pending::Stage(id, hash, stage.id.clone()));
        state.prompt = Some(Prompt::choice(
            ITEMS,
            "status",
            &format!("status: {}", stage.name),
            StageStatus::ALL.iter().map(ToString::to_string).collect(),
            StageStatus::ALL
                .iter()
                .position(|s| *s == stage.status)
                .unwrap_or(0),
        ));
    }
    effects
}

/// What a failed op leaves behind: the text of a rename comes back in a new prompt, and a tick
/// that was submitted may be made again.
fn failed(state: &mut State, request: &OpRequest) {
    let items = &mut state.items;
    match request {
        OpRequest::Update {
            id,
            expect: Expect::Hash(hash),
            patch,
        } => {
            if let Some(text) = &patch.title {
                items.failed.push_back(Draft {
                    pending: Pending::Rename(*id, *hash),
                    prompt: Prompt::line(ITEMS, "rename", "rename item", text),
                });
            }
        }
        OpRequest::SetStage {
            id,
            expect: Expect::Hash(hash),
            status: StageStatus::Done,
            ..
        } if items
            .ticks
            .get(id)
            .is_some_and(|tick| tick.submitted && tick.hash == *hash) =>
        {
            items.ticks.remove(id);
        }
        _ => (),
    }
}

/// The last entry of a new todo's workflow chooser (Q42): the todo starts with its own stages.
const OWN_STAGES: &str = "None, my own stages";
/// The outline's indent grows two columns per level up to this many columns.
const OUTLINE_INDENT: usize = 12;
/// A row of the outline is cut at this many columns.
const OUTLINE_TITLE: usize = 60;
/// From this depth on a row names its parent, because the indent no longer shows it.
const OUTLINE_RESCUE_DEPTH: usize = 7;
/// The parent named by a deep row is cut at this many columns.
const OUTLINE_PARENT: usize = 24;
/// The title of the moved item in the prompt's heading is cut at this many columns.
const MOVE_TITLE: usize = 40;

/// The rows of the move prompt: what each stands for, how it is drawn and the one that opens
/// selected.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParentOutline {
    parents: Vec<Option<ItemId>>,
    labels: Vec<String>,
    selected: usize,
}

/// The outline of the whole tree for the move prompt: "Top level", then every item in outline
/// order except `moving` and its subtree (D46). Pure given the index and the theme's ellipsis.
fn parent_outline(index: &noted_core::Index, theme: &Theme, moving: ItemId) -> ParentOutline {
    let current = index.get(&moving).and_then(|entry| entry.parent);
    let mut walk: Vec<(ItemId, usize)> = Vec::new();
    // `moving` is seen from the start, so neither it nor anything below it is listed.
    let mut seen = HashSet::from([moving]);
    let mut stack: Vec<(ItemId, usize)> = index
        .roots()
        .iter()
        .chain(index.lost())
        .rev()
        .map(|id| (*id, 0))
        .collect();
    while let Some((id, depth)) = stack.pop() {
        if index.get(&id).is_none() || !seen.insert(id) {
            continue;
        }
        walk.push((id, depth));
        stack.extend(
            index
                .children(&id)
                .iter()
                .rev()
                .map(|child| (*child, depth + 1)),
        );
    }
    let mut titles: BTreeMap<&str, usize> = BTreeMap::new();
    for (id, _) in &walk {
        if let Some(entry) = index.get(id) {
            *titles.entry(entry.title.as_str()).or_default() += 1;
        }
    }
    let mut parents = vec![None];
    let mut labels = vec![if current.is_none() {
        "Top level (now)".to_owned()
    } else {
        "Top level".to_owned()
    }];
    for (id, depth) in walk {
        let Some(entry) = index.get(&id) else {
            continue;
        };
        let mut label = " ".repeat((depth * 2).min(OUTLINE_INDENT));
        label.push_str(&theme.truncate(&entry.title, OUTLINE_TITLE));
        if titles.get(entry.title.as_str()).is_some_and(|n| *n > 1) {
            let text = id.to_string();
            let tail = text.char_indices().rev().nth(5).map_or(0, |(at, _)| at);
            label.push_str(&format!(" ({})", &text[tail..]));
        }
        if current == Some(id) {
            label.push_str(" (now)");
        }
        if depth >= OUTLINE_RESCUE_DEPTH
            && let Some(parent) = entry.parent.and_then(|p| index.get(&p))
        {
            label.push_str("  in ");
            label.push_str(&theme.truncate(&parent.title, OUTLINE_PARENT));
        }
        parents.push(Some(id));
        labels.push(label);
    }
    let selected = parents.iter().position(|p| *p == current).unwrap_or(0);
    ParentOutline {
        parents,
        labels,
        selected,
    }
}

fn ask(state: &mut State, prompt: Prompt, pending: Pending) {
    state.prompt = Some(prompt);
    state.items.pending = Some(pending);
}

fn title_prompt(state: &mut State, observed: ObservedIndex, new: NewItem) {
    ask(
        state,
        Prompt::line(ITEMS, "create", "new item title", ""),
        Pending::Create(observed, new),
    );
}

fn answer_prompt(state: &mut State, answer: &Answer) -> Vec<Effect> {
    let Some(pending) = state.items.pending.take() else {
        return vec![];
    };
    let effect = match (pending, answer) {
        (Pending::Create(index, mut new), Answer::Text(title)) => {
            new.title = title.clone();
            op(OpRequest::Create(index, new))
        }
        (Pending::Workflow(index, mut new, options), Answer::Choice(n)) => {
            if *n == options.len() {
                new.workflow = None;
                new.own_stages = true;
            } else {
                let Some(slug) = options.get(*n) else {
                    return vec![];
                };
                new.workflow = Some(slug.clone());
            }
            title_prompt(state, index, new);
            return vec![];
        }
        (Pending::Rename(id, hash), Answer::Text(title)) => op(OpRequest::Update {
            id,
            expect: Expect::Hash(hash),
            patch: ItemPatch {
                title: Some(title.clone()),
                ..Default::default()
            },
        }),
        (Pending::Move(observed, id, parents), Answer::Choice(n)) => {
            let (Some(parent), Some(entry)) = (parents.get(*n), observed.0.get(&id)) else {
                return vec![];
            };
            if *parent == entry.parent {
                // `Last` under the parent it already has would be a reorder nobody asked for.
                let text = match parent.and_then(|p| observed.0.get(&p)) {
                    Some(parent) => format!(
                        "already under {}",
                        state.shared.theme.truncate(&parent.title, MOVE_TITLE)
                    ),
                    None => "already at the top level".to_owned(),
                };
                state.shared.message = Some(Message::notice(text));
                return vec![];
            }
            op(OpRequest::Move {
                id,
                expect: Expect::Hash(entry.hash),
                to: Placement::Last(*parent),
                observed,
            })
        }
        (Pending::Delete(observed, id), Answer::Yes) => op(OpRequest::Delete {
            observed,
            id,
            mode: DeleteMode::Subtree,
        }),
        (Pending::Cancel(id, hash, cancelled), Answer::Yes) => op(OpRequest::SetCancelled {
            id,
            expect: Expect::Hash(hash),
            cancelled,
        }),
        (Pending::Links(links), Answer::Choice(n)) => {
            return links.get(*n).cloned().into_iter().collect();
        }
        (Pending::Stage(id, hash, stage), Answer::Choice(n)) => {
            let Some(status) = StageStatus::ALL.get(*n) else {
                return vec![];
            };
            stage_op(id, hash, stage, *status)
        }
        _ => return vec![],
    };
    vec![effect]
}

fn is_plain(key: KeyEvent) -> bool {
    (key.modifiers - KeyModifiers::SHIFT).is_empty()
}

fn key_pressed(state: &mut State, key: KeyEvent) -> Option<Vec<Effect>> {
    state.items.status_lookup = None;
    if state.items.focus == Focus::Filter {
        return filter_key(state, key);
    }
    if key.code == KeyCode::Esc && is_plain(key) {
        if state.items.focus == Focus::Preview {
            state.items.focus = Focus::List;
            return Some(vec![]);
        }
        if !state.items.filter.is_default() {
            return Some(refilter(state, ItemFilter::default(), true));
        }
        return None;
    }
    let action = keymap::action(ITEMS, key)?;
    Some(act(state, action))
}

/// The keys of the filter line. Every printable character is text; the named keys move the
/// cursor, change the focus or still reach the global keys (`Ctrl-P`, `Esc` is the line's).
fn filter_key(state: &mut State, key: KeyEvent) -> Option<Vec<Effect>> {
    let request = match key.code {
        KeyCode::Char(c) if is_plain(key) && !c.is_control() => Some(InputRequest::InsertChar(c)),
        KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => {
            Some(InputRequest::DeleteLine)
        }
        KeyCode::Backspace if is_plain(key) => Some(InputRequest::DeletePrevChar),
        KeyCode::Delete if is_plain(key) => Some(InputRequest::DeleteNextChar),
        KeyCode::Left if is_plain(key) => Some(InputRequest::GoToPrevChar),
        KeyCode::Right if is_plain(key) => Some(InputRequest::GoToNextChar),
        KeyCode::Home if is_plain(key) => Some(InputRequest::GoToStart),
        KeyCode::End if is_plain(key) => Some(InputRequest::GoToEnd),
        _ => None,
    };
    if let Some(request) = request {
        let changed = state
            .items
            .line
            .handle(request)
            .is_some_and(|change| change.value);
        return Some(if changed { retype(state) } else { vec![] });
    }
    match key.code {
        KeyCode::Enter | KeyCode::Esc if is_plain(key) => {
            state.items.focus = Focus::List;
            let filter = state.items.filter.clone();
            Some(refilter(state, filter, true))
        }
        KeyCode::Tab | KeyCode::BackTab => {
            // Leaving the line any way shows the filter as its canonical words, as Enter does.
            let action = keymap::action(ITEMS, key)?;
            let filter = state.items.filter.clone();
            let mut effects = refilter(state, filter, true);
            effects.extend(act(state, action));
            Some(effects)
        }
        KeyCode::F(1) => Some(vec![Effect::Msg(Box::new(Msg::Go(ViewId::Help)))]),
        KeyCode::Down | KeyCode::Up | KeyCode::PageDown | KeyCode::PageUp if is_plain(key) => {
            let action = keymap::action(ITEMS, key)?;
            Some(move_selection(state, action))
        }
        _ => None,
    }
}

/// A paste is one edit at the cursor and one read of the words, as the other single-line fields
/// take it: a line break or a tab is a space (CR LF one), other control characters are dropped.
fn paste(state: &mut State, text: &str) -> Vec<Effect> {
    let text = text.replace("\r\n", " ").replace(['\r', '\n', '\t'], " ");
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    if text.is_empty() {
        return vec![];
    }
    let line = &state.items.line;
    let mut value = line.value().to_owned();
    let at = value
        .char_indices()
        .nth(line.cursor())
        .map_or(value.len(), |(at, _)| at);
    value.insert_str(at, &text);
    let cursor = line.cursor() + text.chars().count();
    state.items.line = Input::new(value).with_cursor(cursor);
    retype(state)
}

/// Typing re-reads the words of the line and redraws at once.
fn retype(state: &mut State) -> Vec<Effect> {
    let filter = ItemFilter::from_words(state.items.line.value());
    refilter(state, filter, false)
}

fn page(state: &State) -> usize {
    usize::from(state.shared.size.1.saturating_sub(10)).max(1)
}

fn move_selection(state: &mut State, action: Action) -> Vec<Effect> {
    if state.items.focus == Focus::Preview {
        let (lines, height) = preview_metrics(state);
        let (max, page) = (lines.saturating_sub(height), height.max(1));
        let scroll = state.items.scroll.min(max);
        state.items.scroll = match action {
            Action::Down => (scroll + 1).min(max),
            Action::Up => scroll.saturating_sub(1),
            Action::First => 0,
            Action::Last => max,
            Action::PageDown => (scroll + page).min(max),
            Action::PageUp => scroll.saturating_sub(page),
            _ => scroll,
        };
        return vec![];
    }
    let listing = Listing::new(state);
    let last = listing.rows.len().saturating_sub(1);
    let next = match action {
        Action::Down => (listing.at + 1).min(last),
        Action::Up => listing.at.saturating_sub(1),
        Action::First => 0,
        Action::Last => last,
        Action::PageDown => (listing.at + page(state)).min(last),
        Action::PageUp => listing.at.saturating_sub(page(state)),
        _ => listing.at,
    };
    let id = listing.rows.get(next).map(|row| row.id);
    select(state, id)
}

fn cycle<T: Copy + PartialEq>(all: &[T], current: T, step: isize) -> T {
    let at = all.iter().position(|item| *item == current).unwrap_or(0);
    let len = all.len() as isize;
    all[(at as isize + step).rem_euclid(len) as usize]
}

fn next_sort(filter: &ItemFilter) -> ItemSort {
    let mut sort = filter.sort;
    for _ in 0..ItemSort::ALL.len() {
        sort = cycle(&ItemSort::ALL, sort, 1);
        if sort != ItemSort::Best || has_text(filter) {
            return sort;
        }
    }
    filter.sort
}

fn act(state: &mut State, action: Action) -> Vec<Effect> {
    if !offers(state, action) {
        return vec![];
    }
    let filter = state.items.filter.clone();
    match action {
        Action::Down
        | Action::Up
        | Action::First
        | Action::Last
        | Action::PageDown
        | Action::PageUp => return move_selection(state, action),
        Action::NextTab | Action::PrevTab => {
            let panels = panels(state);
            let at = panels
                .iter()
                .position(|f| *f == state.items.focus)
                .unwrap_or(0);
            let step = if action == Action::NextTab {
                1
            } else {
                panels.len() - 1
            };
            state.items.focus = panels[(at + step) % panels.len()];
            return vec![];
        }
        Action::Sort => {
            return refilter(
                state,
                ItemFilter {
                    sort: next_sort(&filter),
                    ..filter
                },
                true,
            );
        }
        Action::StatePrev | Action::StateNext => {
            let step = if action == Action::StateNext { 1 } else { -1 };
            return refilter(
                state,
                ItemFilter {
                    state: cycle(&ItemState::ALL, filter.state, step),
                    ..filter
                },
                true,
            );
        }
        Action::Kind => {
            let kind = match filter.kind {
                None => Some(Kind::Note),
                Some(Kind::Note) => Some(Kind::Todo),
                Some(Kind::Todo) => None,
            };
            return refilter(state, ItemFilter { kind, ..filter }, true);
        }
        Action::ClearFilter => return refilter(state, ItemFilter::default(), true),
        Action::FilterTag => {
            state.prompt = Some(Prompt::line(
                ITEMS,
                "tag",
                "filter by label",
                &filter.labels.join(" "),
            ));
            return vec![];
        }
        _ => (),
    }

    let observed = ObservedIndex(state.shared.index.clone());
    let index = observed.0.clone();
    let listing = Listing::new(state);
    let selected = listing.id();
    state.items.selected = selected;
    if matches!(
        action,
        Action::AddSibling | Action::AddChild | Action::AddTodo | Action::AddChildTodo
    ) {
        let place = match (action, selected) {
            (Action::AddChild | Action::AddChildTodo, _) => Placement::Last(selected),
            (_, Some(id)) => Placement::After(id),
            _ => Placement::Last(None),
        };
        let new = NewItem {
            place,
            ..Default::default()
        };
        if matches!(action, Action::AddTodo | Action::AddChildTodo) {
            let options: Vec<_> = state
                .shared
                .workflows
                .iter()
                .map(|(slug, _)| slug.clone())
                .collect();
            let default = options
                .iter()
                .position(|s| s == &state.shared.default_workflow)
                .unwrap_or(0);
            let mut labels = options.clone();
            labels.push(OWN_STAGES.to_owned());
            ask(
                state,
                Prompt::choice(ITEMS, "workflow", "choose workflow", labels, default),
                Pending::Workflow(
                    observed,
                    NewItem {
                        kind: Kind::Todo,
                        ..new
                    },
                    options,
                ),
            );
        } else {
            title_prompt(state, observed, new);
        }
        return vec![];
    }
    let Some(id) = selected else { return vec![] };
    let Some(entry) = index.get(&id) else {
        return vec![];
    };
    let hash = entry.hash;
    let expect = Expect::Hash(hash);
    match action {
        Action::Expand => {
            state.items.expanded.insert(id);
        }
        Action::Collapse => {
            if listing
                .row()
                .is_some_and(|row| row.fold == Some(true) && !row.open)
            {
                state.items.expanded.remove(&id);
            } else if let Some(parent) = listing.parent() {
                return select(state, Some(parent));
            }
        }
        Action::Open => return vec![Effect::Msg(Box::new(Msg::OpenItem(id)))],
        Action::Edit => return vec![Effect::Msg(Box::new(Msg::OpenEditor(id, hash)))],
        Action::ExternalEdit => return vec![Effect::Edit(id, hash)],
        Action::CopyLink => return vec![Effect::Copy(format!("noted:{id}"))],
        Action::Rename => ask(
            state,
            Prompt::line(ITEMS, "rename", "rename item", &entry.title),
            Pending::Rename(id, hash),
        ),
        Action::CancelReopen => {
            if let Some(todo) = &entry.todo {
                let cancel = todo.state != TodoState::Cancelled;
                let verb = if cancel { "cancel" } else { "reopen" };
                ask(
                    state,
                    Prompt::confirm(ITEMS, "cancel", &format!("{verb} {}?", entry.title)),
                    Pending::Cancel(id, hash, cancel),
                );
            }
        }
        Action::Delete => ask(
            state,
            Prompt::confirm(
                ITEMS,
                "delete",
                &format!("delete {} and its descendants?", entry.title),
            ),
            Pending::Delete(observed, id),
        ),
        Action::Move => {
            let theme = &state.shared.theme;
            let outline = parent_outline(&index, theme, id);
            let (open, close) = if theme.ascii {
                ("\"", "\"")
            } else {
                ("“", "”")
            };
            let title = format!(
                "new parent of {open}{}{close}",
                theme.truncate(&entry.title, MOVE_TITLE)
            );
            let prompt = Prompt::choice(ITEMS, "move", &title, outline.labels, outline.selected);
            ask(state, prompt, Pending::Move(observed, id, outline.parents));
        }
        Action::ReorderUp | Action::ReorderDown => {
            let siblings = entry.parent.map_or(index.roots(), |p| index.children(&p));
            if let Some(n) = siblings.iter().position(|s| *s == id) {
                let to = if action == Action::ReorderUp {
                    n.checked_sub(1).map(|i| Placement::Before(siblings[i]))
                } else {
                    siblings.get(n + 1).copied().map(Placement::After)
                };
                if let Some(to) = to {
                    return vec![op(OpRequest::Move {
                        observed,
                        id,
                        to,
                        expect,
                    })];
                }
            }
        }
        Action::Tick => {
            state.items.ticks.insert(
                id,
                Tick {
                    hash,
                    submitted: false,
                },
            );
            return vec![Effect::LoadItem(id)];
        }
        Action::SetStatus => {
            state.items.status_lookup = Some((id, hash));
            return vec![Effect::LoadItem(id)];
        }
        Action::OpenLink => {
            let Some(detail) = state
                .items
                .detail
                .as_ref()
                .filter(|d| d.item.id == id && d.hash == hash)
            else {
                state.shared.message = Some(Message::notice("loading item; try again"));
                return vec![Effect::LoadItem(id)];
            };
            let (labels, actions) = links(detail);
            if actions.len() <= 1 {
                return actions;
            }
            ask(
                state,
                Prompt::choice(ITEMS, "link", "open link", labels, 0),
                Pending::Links(actions),
            );
        }
        _ => (),
    }
    vec![]
}

fn links(detail: &ItemDetail) -> (Vec<String>, Vec<Effect>) {
    let item = &detail.item;
    let body = noted_core::index::links::extract(&item.body);
    let mut labels = vec![];
    let mut actions = vec![];
    for r in &item.resources {
        // A repository has no address to open: its `git` address is not a link.
        if r.kind() == noted_core::item::ResourceKind::Repository {
            continue;
        }
        let label = r.title.as_deref().unwrap_or(&r.url);
        if let Some(hash) = r.archive {
            labels.push(format!("{label} (archived copy)"));
            actions.push(Effect::OpenBlob(hash));
        }
        labels.push(label.to_owned());
        actions.push(Effect::OpenUrl(r.url.clone()));
    }
    for url in body.urls {
        if !item.resources.iter().any(|r| r.url == url) {
            labels.push(url.clone());
            actions.push(Effect::OpenUrl(url));
        }
    }
    for id in body.items {
        labels.push(format!("noted:{id}"));
        actions.push(Effect::Msg(Box::new(Msg::OpenItem(id))));
    }
    (labels, actions)
}

/// The panels that `Tab` visits: the filter, the list and, when it is drawn, the preview.
fn panels(state: &State) -> Vec<Focus> {
    let mut panels = vec![Focus::Filter, Focus::List];
    if preview_shown(state) {
        panels.push(Focus::Preview);
    }
    panels
}

/// Whether the frame has a preview next to the list (from the size, as `draw` decides).
fn preview_shown(state: &State) -> bool {
    let (width, height) = state.shared.size;
    let has_rows = || !Listing::new(state).rows.is_empty();
    split(state, width, Rect::new(0, 0, width, height), has_rows)
        .preview
        .is_some()
}

/// The panels of the view in `area`, which is `width` columns of a frame. `draw` and the scroll
/// of the preview both take their sizes from here, so that a key never works to a size that is
/// not the one on screen.
struct Split {
    filter: Option<Rect>,
    list: Rect,
    preview: Option<Rect>,
}

fn split(state: &State, width: u16, area: Rect, has_rows: impl FnOnce() -> bool) -> Split {
    match state.shared.class() {
        SizeClass::Compact if width >= PREVIEW_FROM && has_rows() => {
            // At the split threshold leave room for the ASCII stage glyph and its name.
            let list_width = (u32::from(area.width) * 56 / 100) as u16;
            let list_width = list_width.min(50).min(area.width.saturating_sub(32));
            let [list, preview] =
                Layout::horizontal([Constraint::Length(list_width), Constraint::Fill(1)])
                    .areas(area);
            Split {
                filter: None,
                list,
                preview: Some(preview),
            }
        }
        SizeClass::Compact => Split {
            filter: None,
            list: area,
            preview: None,
        },
        class => {
            let [filter, rest] =
                Layout::vertical([Constraint::Length(3), Constraint::Fill(1)]).areas(area);
            let percent = if class == SizeClass::Extra { 50 } else { 45 };
            let preview = (u32::from(area.width) * percent / 100) as u16;
            let preview = preview.max(PREVIEW_MIN).min(area.width);
            let [list, preview] =
                Layout::horizontal([Constraint::Fill(1), Constraint::Length(preview)]).areas(rest);
            Split {
                filter: Some(filter),
                list,
                preview: Some(preview),
            }
        }
    }
}

/// Whether this view binds the action and it acts now.
pub fn offers(state: &State, action: Action) -> bool {
    use Action::*;
    let items = &state.items;
    if items.focus == Focus::Filter {
        return match action {
            Down | Up | PageDown | PageUp => !Listing::new(state).rows.is_empty(),
            NextTab | PrevTab | ViewHelp => true,
            _ => false,
        };
    }
    match action {
        Sort | StatePrev | StateNext | Kind | FilterTag | NextTab | PrevTab | AddSibling
        | AddChild => return true,
        AddTodo | AddChildTodo => return !state.shared.workflows.is_empty(),
        ClearFilter => return !items.filter.is_default(),
        _ => (),
    }
    let listing = Listing::new(state);
    let tree = !is_flat(&items.filter);
    let entry = listing.id().and_then(|id| state.shared.index.get(&id));
    let row = listing.row();
    let preview = items.focus == Focus::Preview;
    match action {
        Up | First | Down | Last | PageUp | PageDown if !preview => !listing.rows.is_empty(),
        Up | First | Down | Last | PageUp | PageDown => items.detail.is_some(),
        Expand => tree && row.is_some_and(|r| r.fold == Some(false)),
        Collapse => {
            tree && row
                .is_some_and(|r| (r.fold == Some(true) && !r.open) || listing.parent().is_some())
        }
        ReorderUp | ReorderDown => {
            let index = &state.shared.index;
            tree && entry.is_some_and(|e| {
                let siblings = e.parent.map_or(index.roots(), |p| index.children(&p));
                siblings.iter().position(|id| *id == e.id).is_some_and(|i| {
                    if action == ReorderUp {
                        i > 0
                    } else {
                        i + 1 < siblings.len()
                    }
                })
            })
        }
        Move => tree && entry.is_some(),
        CancelReopen => entry.is_some_and(|e| e.todo.is_some()),
        Tick => entry.is_some_and(|e| {
            !items.ticks.contains_key(&e.id)
                && e.todo.as_ref().is_some_and(|t| {
                    t.state == TodoState::Open
                        && t.current_stage.is_some()
                        && t.waits_for.is_empty()
                })
        }),
        SetStatus => entry.is_some_and(|e| e.todo.is_some() && e.progress.total > 0),
        OpenLink => items
            .detail
            .as_ref()
            .is_some_and(|d| !links(d).1.is_empty()),
        Open | Edit | ExternalEdit | CopyLink | Rename | Delete => entry.is_some(),
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------
// Drawing

/// Draws the view into `area` (the frame without the status line and the command section).
pub fn draw(state: &State, frame: &mut Frame, area: Rect) {
    let listing = Listing::new(state);
    match state.shared.class() {
        SizeClass::Compact => draw_compact(state, &listing, frame, area),
        SizeClass::Wide | SizeClass::Extra => draw_wide(state, &listing, frame, area),
    }
}

fn draw_compact(state: &State, listing: &Listing, frame: &mut Frame, area: Rect) {
    let theme = &state.shared.theme;
    let Split {
        list: list_area,
        preview: preview_area,
        ..
    } = split(state, frame.area().width, area, || !listing.rows.is_empty());
    let inner = Panel::new(
        "Items",
        Some(listing.matches.to_string()),
        state.prompt.is_none() && state.items.focus != Focus::Preview,
    )
    .draw(theme, frame, list_area);
    let [line, rest] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(inner);
    draw_line(state, listing, frame, line);
    let flat = is_flat(&state.items.filter);
    let details = flat && list_area.width < DETAILS_BELOW && rest.height >= 5;
    let (rows, below) = if details {
        let [rows, below] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(3)]).areas(rest);
        (rows, Some(below))
    } else {
        (rest, None)
    };
    draw_rows(state, listing, frame, rows, false);
    if let Some(below) = below {
        draw_details(state, listing, frame, below);
    }
    if let Some(preview) = preview_area {
        draw_preview(state, listing, frame, preview, false);
    }
}

fn draw_wide(state: &State, listing: &Listing, frame: &mut Frame, area: Rect) {
    let theme = &state.shared.theme;
    let Split {
        filter: Some(filter),
        list,
        preview: Some(preview_area),
    } = split(state, frame.area().width, area, || true)
    else {
        return;
    };
    let focus = |panel: Focus| state.prompt.is_none() && state.items.focus == panel;
    let inner = Panel::new("Filter", None, focus(Focus::Filter)).draw(theme, frame, filter);
    draw_line(state, listing, frame, inner);
    let inner = Panel::new(
        "Items",
        Some(listing.matches.to_string()),
        focus(Focus::List),
    )
    .draw(theme, frame, list);
    draw_rows(state, listing, frame, inner, true);
    draw_preview(state, listing, frame, preview_area, true);
}

/// The filter line: `/`, the words and, dim at the right, `12 of 31`.
fn draw_line(state: &State, listing: &Listing, frame: &mut Frame, area: Rect) {
    let theme = &state.shared.theme;
    let line = &state.items.line;
    let count = format!(
        "{}{} of {}",
        listing.matches,
        if listing.truncated { "+" } else { "" },
        listing.total
    );
    let count_width = u16::try_from(count.width() + 1).unwrap_or(u16::MAX);
    let count_width = if area.width >= count_width + 14 {
        count_width
    } else {
        0
    };
    let [label, input, right] = Layout::horizontal([
        Constraint::Length(2),
        Constraint::Fill(1),
        Constraint::Length(count_width),
    ])
    .areas(area);
    frame.render_widget(
        Paragraph::new("/ ").style(theme.accent().add_modifier(Modifier::BOLD)),
        label,
    );
    if count_width > 0 {
        frame.render_widget(
            Paragraph::new(Span::styled(count, theme.dim())).right_aligned(),
            right,
        );
    }
    if input.is_empty() {
        return;
    }
    if line.value().is_empty() {
        let hint = theme.truncate(
            "text  kind:todo  state:open  #label  due:week  sort:due",
            usize::from(input.width),
        );
        frame.render_widget(Paragraph::new(hint).style(theme.dim()), input);
    }
    if !typing(state) {
        let text = theme.truncate(line.value(), usize::from(input.width));
        frame.render_widget(Paragraph::new(text), input);
        return;
    }
    let scroll = line.visual_scroll(usize::from(input.width.saturating_sub(1)));
    frame.render_widget(
        Paragraph::new(line.value()).scroll((0, u16::try_from(scroll).unwrap_or(u16::MAX))),
        input,
    );
    if state.prompt.is_none() {
        let column = line.visual_cursor().saturating_sub(scroll);
        let column = u16::try_from(column).unwrap_or(u16::MAX);
        frame.set_cursor_position((input.x + column.min(input.width.saturating_sub(1)), input.y));
    }
}

/// The hint of a list without rows.
fn empty_hint(state: &State, listing: &Listing) -> &'static str {
    if listing.total == 0 {
        "No items yet - a adds one"
    } else if state.shared.theme.ascii {
        "no matching items - 0 clears the filter"
    } else {
        "no matching items · 0 clears the filter"
    }
}

fn draw_rows(state: &State, listing: &Listing, frame: &mut Frame, area: Rect, wide: bool) {
    let theme = &state.shared.theme;
    if listing.rows.is_empty() {
        theme.empty(frame, area, empty_hint(state, listing));
        return;
    }
    let width = usize::from(area.width);
    let height = usize::from(area.height);
    let flat = is_flat(&state.items.filter);
    let heading = listing.rows.iter().position(|row| row.lost);
    let cursor = listing.at + usize::from(heading.is_some_and(|at| at <= listing.at));
    let skip = (cursor + 1).saturating_sub(height);
    let positions = title_positions(state);
    let columns = wide.then(|| columns(state, &listing.rows, width));
    let bar_column = if wide {
        0
    } else {
        bar_column(state, &listing.rows, width)
    };
    let mut lines = Vec::with_capacity(height);
    let mut line_no = 0;
    for (at, row) in listing.rows.iter().enumerate() {
        if heading == Some(at) {
            if line_no >= skip && lines.len() < height {
                lines.push(theme.heading("Lost and found", None, false));
            }
            line_no += 1;
        }
        if line_no >= skip && lines.len() < height {
            let selected = at == listing.at;
            let line = if let Some(columns) = &columns {
                wide_line(
                    state,
                    row,
                    width,
                    columns,
                    flat,
                    selected,
                    positions.as_ref(),
                )
            } else {
                compact_line(
                    state,
                    row,
                    width,
                    bar_column,
                    flat,
                    selected,
                    positions.as_ref(),
                )
            };
            lines.extend(line);
        }
        line_no += 1;
        if lines.len() >= height {
            break;
        }
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// The characters of a title that the free text of the filter matches, for the underline.
fn title_positions(state: &State) -> Option<(String, String)> {
    let text = state.items.filter.text.as_deref()?.trim();
    (!text.is_empty()).then(|| (text.to_owned(), String::new()))
}

fn title_spans(
    state: &State,
    title: &str,
    full: &str,
    query: Option<&(String, String)>,
) -> Vec<Span<'static>> {
    let theme = &state.shared.theme;
    let positions = query
        .and_then(|(text, _)| title_match_positions(full, text))
        .unwrap_or_default();
    if positions.is_empty() {
        return vec![Span::raw(title.to_owned())];
    }
    let mut spans: Vec<Span<'static>> = vec![];
    for (at, c) in title.chars().enumerate() {
        let style = if positions.contains(&at) {
            theme.accent().add_modifier(Modifier::UNDERLINED)
        } else {
            Style::default()
        };
        if let Some(last) = spans.last_mut()
            && last.style == style
        {
            last.content.to_mut().push(c);
        } else {
            spans.push(Span::styled(c.to_string(), style));
        }
    }
    spans
}

fn progress_text(state: &State, e: &Entry) -> String {
    let theme = &state.shared.theme;
    let total = state.shared.index.rollup(&e.id);
    let own = if e.todo.is_some() { e.progress } else { total };
    let mut counts = String::new();
    if !own.is_empty() {
        counts = format!(
            " {} {}",
            progress::bar(own, progress::CELLS, theme),
            progress::label(own)
        );
    }
    if e.todo.is_some() && !total.is_empty() && total != own {
        counts.push_str(&format!(
            " tree {} {}",
            progress::bar(total, progress::CELLS, theme),
            progress::label(total)
        ));
    }
    counts
}

/// Where the progress column starts in a compact list: after the widest title that leaves room.
fn bar_column(state: &State, rows: &[Visible], width: usize) -> usize {
    let theme = &state.shared.theme;
    let glyph_columns = if theme.ascii { 3 } else { 1 };
    let mut widest = 0;
    let mut cap = width.saturating_sub(2);
    for row in rows {
        if let Some(entry) = state.shared.index.get(&row.id) {
            let indent = (row.depth * 2).min(width / 3);
            widest = widest.max(indent + 3 + glyph_columns + entry.title.width());
            cap = cap.min(width.saturating_sub(2 + progress_text(state, entry).width()));
        }
    }
    widest.min(cap)
}

/// A row of a compact list: the Tree's row of v1.2.
fn compact_line(
    state: &State,
    row: &Visible,
    width: usize,
    bar_column: usize,
    flat: bool,
    selected: bool,
    query: Option<&(String, String)>,
) -> Option<Line<'static>> {
    let theme = &state.shared.theme;
    let e = state.shared.index.get(&row.id)?;
    let depth = if flat { 0 } else { row.depth };
    let mut line = Line::from(vec![
        Span::raw(" ".repeat((depth * 2).min(width / 3))),
        Span::styled(theme.fold(row.fold), theme.dim()),
        Span::raw(" "),
        theme.glyph(e),
        Span::raw(if theme.ascii && e.todo.is_none() {
            "   "
        } else {
            " "
        }),
    ]);
    let counts = progress_text(state, e);
    let space = width.saturating_sub(2 + line.width() + counts.width());
    let title = theme.truncate(&e.title, space.min(bar_column.saturating_sub(line.width())));
    line.spans
        .extend(title_spans(state, &title, &e.title, query));
    if !counts.is_empty() {
        line.push_span(" ".repeat(bar_column.saturating_sub(line.width())));
        line.push_span(Span::styled(counts, theme.dim()));
    }
    if let Some(date) = e.todo.as_ref().and_then(|t| t.due)
        && width >= line.width() + 14
    {
        line.push_span(Span::styled(
            format!("  {date}"),
            theme.due(date < state.shared.today()),
        ));
    }
    for tag in &e.tags {
        let available = width.saturating_sub(3 + line.width());
        if available == 0 {
            break;
        }
        line.push_span(" ");
        line.push_span(Span::styled(
            theme.truncate(tag, available),
            theme.label(state.shared.config.labels.get(tag)),
        ));
    }
    if !row.matched {
        line = line.patch_style(theme.dim());
    }
    Some(theme.row(selected, line))
}

/// The columns after the title of a wide row, in the order they appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Columns {
    progress: bool,
    due: bool,
    state: bool,
    labels: usize,
}

const DUE_WIDTH: usize = 6;
const STATE_WIDTH: usize = 9;

fn progress_width() -> usize {
    usize::from(progress::CELLS) + 6
}

impl Columns {
    fn total(&self) -> usize {
        let mut total = 0;
        if self.progress {
            total += GAP + progress_width();
        }
        if self.due {
            total += GAP + DUE_WIDTH;
        }
        if self.state {
            total += GAP + STATE_WIDTH;
        }
        if self.labels > 0 {
            total += GAP + self.labels;
        }
        total
    }
}

fn labels_width(e: &Entry) -> usize {
    e.tags
        .iter()
        .map(|tag| tag.width() + 1)
        .sum::<usize>()
        .saturating_add(e.tags.len().saturating_sub(1))
        .saturating_sub(e.tags.len())
}

/// Chooses the columns after the title: each appears only while the title keeps 24 columns.
fn columns(state: &State, rows: &[Visible], width: usize) -> Columns {
    let room = width.saturating_sub(2 + TITLE_MIN);
    let mut columns = Columns {
        progress: false,
        due: false,
        state: false,
        labels: 0,
    };
    let mut used = 0;
    if used + GAP + progress_width() > room {
        return columns;
    }
    columns.progress = true;
    used += GAP + progress_width();
    // A column that no row fills is not drawn.
    let dated = rows
        .iter()
        .filter_map(|row| state.shared.index.get(&row.id))
        .any(|e| e.todo.as_ref().is_some_and(|todo| todo.due.is_some()));
    if dated {
        if used + GAP + DUE_WIDTH > room {
            return columns;
        }
        columns.due = true;
        used += GAP + DUE_WIDTH;
    }
    if used + GAP + STATE_WIDTH > room {
        return columns;
    }
    columns.state = true;
    used += GAP + STATE_WIDTH;
    let widest = rows
        .iter()
        .filter_map(|row| state.shared.index.get(&row.id))
        .map(labels_width)
        .max()
        .unwrap_or(0);
    let left = room - used;
    if widest > 0 && left >= GAP + 5 {
        columns.labels = widest.min(left - GAP);
    }
    columns
}

fn short_date(date: jiff::civil::Date) -> String {
    let month = usize::try_from(date.month().max(1) - 1).unwrap_or(0);
    format!("{} {}", date.day(), MONTHS[month.min(11)])
}

fn state_word(entry: &Entry) -> &'static str {
    match noted_core::work_state(entry) {
        None => "",
        Some(WorkState::NotStarted) => "todo",
        Some(WorkState::InProgress) => "doing",
        Some(WorkState::Blocked) => "blocked",
        Some(WorkState::Done) => "done",
        Some(WorkState::Cancelled) => "cancelled",
    }
}

fn pad(spans: &mut Vec<Span<'static>>, used: usize, width: usize) {
    if used < width {
        spans.push(Span::raw(" ".repeat(width - used)));
    }
}

fn label_spans(state: &State, tags: &[String], width: usize) -> Vec<Span<'static>> {
    let theme = &state.shared.theme;
    let mut spans = vec![];
    let mut used = 0;
    for tag in tags {
        let text = format!("#{tag}");
        let gap = usize::from(used > 0);
        let style = theme.label(state.shared.config.labels.get(tag));
        if used + gap + text.width() <= width {
            if gap == 1 {
                spans.push(Span::raw(" "));
            }
            used += gap + text.width();
            spans.push(Span::styled(text, style));
            continue;
        }
        let room = width.saturating_sub(used + gap);
        if room >= 2 {
            if gap == 1 {
                spans.push(Span::raw(" "));
            }
            spans.push(Span::styled(theme.truncate(&text, room), style));
        } else if let Some(last) = spans.last_mut() {
            let kept = last.content.chars().count().saturating_sub(1);
            let cut: String = last.content.chars().take(kept).collect();
            last.content = format!("{cut}{}", theme.ellipsis()).into();
        }
        break;
    }
    spans
}

/// A row of a wide list: the tree row, or the flat row with its parent, and the columns.
fn wide_line(
    state: &State,
    row: &Visible,
    width: usize,
    columns: &Columns,
    flat: bool,
    selected: bool,
    query: Option<&(String, String)>,
) -> Option<Line<'static>> {
    let theme = &state.shared.theme;
    let index = &state.shared.index;
    let e = index.get(&row.id)?;
    let title_width = width.saturating_sub(2 + columns.total());
    let mut spans: Vec<Span<'static>> = vec![];
    if !flat {
        spans.push(Span::raw(" ".repeat((row.depth * 2).min(title_width / 3))));
        spans.push(Span::styled(theme.fold(row.fold), theme.dim()));
        spans.push(Span::raw(" "));
    }
    spans.push(theme.glyph(e));
    spans.push(Span::raw(if theme.ascii && e.todo.is_none() {
        "   "
    } else {
        " "
    }));
    let left = Line::from(spans.clone()).width();
    let room = title_width.saturating_sub(left);
    let title = theme.truncate(&e.title, room);
    let mut used = left + title.width();
    spans.extend(title_spans(state, &title, &e.title, query));
    if flat
        && let Some(parent) = e.parent.and_then(|p| index.get(&p))
        && room.saturating_sub(title.width()) >= 6
    {
        let text = theme.truncate(
            &format!(" in {}", parent.title),
            room.saturating_sub(title.width()),
        );
        used += text.width();
        spans.push(Span::styled(text, theme.dim()));
    }
    pad(&mut spans, used, title_width);
    if columns.progress {
        spans.push(Span::raw(" ".repeat(GAP)));
        let own = if e.todo.is_some() {
            e.progress
        } else {
            index.rollup(&e.id)
        };
        let text = if own.is_empty() {
            String::new()
        } else {
            format!(
                "{} {}",
                progress::bar(own, progress::CELLS, theme),
                progress::label(own)
            )
        };
        let w = text.width();
        spans.push(Span::styled(text, theme.dim()));
        pad(&mut spans, w, progress_width());
    }
    if columns.due {
        spans.push(Span::raw(" ".repeat(GAP)));
        let due = e.todo.as_ref().and_then(|t| t.due);
        let text = due.map(short_date).unwrap_or_default();
        let w = text.width();
        let overdue = due.is_some_and(|d| d < state.shared.today());
        spans.push(Span::styled(text, theme.due(overdue)));
        pad(&mut spans, w, DUE_WIDTH);
    }
    if columns.state {
        spans.push(Span::raw(" ".repeat(GAP)));
        let word = state_word(e);
        spans.push(Span::styled(word, theme.glyph(e).style));
        pad(&mut spans, word.width(), STATE_WIDTH);
    }
    if columns.labels > 0 {
        spans.push(Span::raw(" ".repeat(GAP)));
        spans.extend(label_spans(state, &e.tags, columns.labels));
    }
    let mut line = Line::from(spans);
    if !row.matched {
        line = line.patch_style(theme.dim());
    }
    Some(theme.row(selected, line))
}

/// UI-8: the selected row's stage, due date and labels, dim, below a compact flat list.
fn draw_details(state: &State, listing: &Listing, frame: &mut Frame, area: Rect) {
    let theme = &state.shared.theme;
    let Some(entry) = listing.id().and_then(|id| state.shared.index.get(&id)) else {
        return;
    };
    let width = usize::from(area.width);
    let mut lines = vec![];
    if let Some(todo) = &entry.todo {
        lines.push((
            format!("Stage: {}", todo.current_stage.as_deref().unwrap_or("-")),
            false,
        ));
        lines.push((
            format!(
                "Due: {}",
                todo.due.map_or_else(|| "-".into(), |d| d.to_string())
            ),
            todo.due.is_some_and(|d| d < state.shared.today()),
        ));
    }
    if !entry.tags.is_empty() || entry.todo.is_some() {
        lines.push((format!("Labels: {}", entry.tags.join(", ")), false));
    }
    let lines: Vec<_> = lines
        .into_iter()
        .map(|(text, overdue)| {
            theme.detail(Span::styled(
                theme.truncate(&text, width.saturating_sub(3)),
                theme.due(overdue),
            ))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_preview(state: &State, listing: &Listing, frame: &mut Frame, area: Rect, wide: bool) {
    let theme = &state.shared.theme;
    let entry = listing.id().and_then(|id| state.shared.index.get(&id));
    let name = entry.map_or("Preview", |e| e.title.as_str());
    let inner = Panel::new(
        name,
        None,
        state.prompt.is_none() && state.items.focus == Focus::Preview,
    )
    .draw(theme, frame, area);
    let Some(entry) = entry else {
        theme.empty(frame, inner, "no item selected");
        return;
    };
    let Some(detail) = state
        .items
        .detail
        .as_ref()
        .filter(|d| d.item.id == entry.id && d.hash == entry.hash)
    else {
        return;
    };
    let lines = preview_lines(state, entry, detail, inner.width, wide);
    let scroll = state
        .items
        .scroll
        .min(lines.len().saturating_sub(usize::from(inner.height)));
    let shown: Vec<_> = lines
        .into_iter()
        .skip(scroll)
        .take(usize::from(inner.height))
        .collect();
    frame.render_widget(Paragraph::new(shown), inner);
}

/// How many lines the preview of the selected item has and how many of them its panel draws,
/// at the size `draw` gives it. `(0, 0)` when no preview is drawn or it has nothing to show.
fn preview_metrics(state: &State) -> (usize, usize) {
    let listing = Listing::new(state);
    let (width, _) = state.shared.size;
    let area = crate::app::body_area(state);
    let panels = split(state, width, area, || !listing.rows.is_empty());
    let Some(preview) = panels.preview else {
        return (0, 0);
    };
    let Some(entry) = listing.id().and_then(|id| state.shared.index.get(&id)) else {
        return (0, 0);
    };
    let Some(detail) = state
        .items
        .detail
        .as_ref()
        .filter(|d| d.item.id == entry.id && d.hash == entry.hash)
    else {
        return (0, 0);
    };
    let inner = Panel::inner(preview);
    let wide = state.shared.class() != SizeClass::Compact;
    let lines = preview_lines(state, entry, detail, inner.width, wide).len();
    (lines, usize::from(inner.height))
}

fn preview_lines(
    state: &State,
    entry: &Entry,
    detail: &ItemDetail,
    width: u16,
    wide: bool,
) -> Vec<Line<'static>> {
    let shared = &state.shared;
    let theme = &shared.theme;
    let item = &detail.item;
    let mut content: Vec<Line<'static>> = vec![];
    if wide {
        let mut head = Line::default();
        match noted_core::work_state(entry) {
            Some(status) => {
                head.push_span(theme.todo(status));
                head.push_span(format!(" {}", state_label(status)));
            }
            None => head.push_span("note"),
        }
        if let Some(todo) = &item.todo {
            if let Some(workflow) = &todo.workflow {
                head.push_span(theme.separator());
                head.push_span(workflow.clone());
            }
            if let Some(due) = todo.due {
                head.push_span(theme.separator());
                head.push_span(Span::styled(
                    format!("due {}", short_date(due)),
                    theme.due(due < shared.today()),
                ));
            }
        }
        content.extend(crate::theme::wrap(&head, width));
        if !item.tags.is_empty() {
            let mut labels = Line::default();
            for tag in &item.tags {
                if !labels.spans.is_empty() {
                    labels.push_span(" ");
                }
                labels.push_span(Span::styled(
                    format!("#{tag}"),
                    theme.label(shared.config.labels.get(tag)),
                ));
            }
            content.extend(crate::theme::wrap(&labels, width));
        }
        content.push(Line::default());
    }
    if let Some(todo) = &item.todo {
        let links = noted_core::graph::tracker_links(&shared.index, &item.id);
        if let Some(lines) = stage_graph(todo, &links, theme, width, wide) {
            content.extend(lines);
        } else {
            for stage in &todo.stages {
                content.push(Line::from(vec![
                    Span::styled(theme.stage(stage.status), theme.status(stage.status)),
                    Span::raw(format!(" {}", stage.name)),
                ]));
            }
        }
        if !todo.stages.is_empty() || wide {
            content.push(Line::default());
        }
    }
    content.extend(markdown::render(
        &item.body,
        &shared.index,
        theme,
        width,
        &mut shared.budget(),
    ));
    content
}

/// The graph of a todo's stages and tracker links for a preview `width` columns wide, drawn as
/// the Item view draws it (`curved` is its rule for a wide frame), with a dim line under it for
/// every dependency that closes a cycle. `None` where the list of the stages says as much: there
/// is no edge to draw, or the drawing does not fit.
fn stage_graph(
    todo: &Todo,
    links: &TrackerLinks<'_>,
    theme: &Theme,
    width: u16,
    curved: bool,
) -> Option<Vec<Line<'static>>> {
    if links.parent.is_none()
        && links.child_count == 0
        && todo.stages.iter().all(|s| s.needs.is_empty())
    {
        return None;
    }
    let layout =
        noted_core::graph::layout(&todo.stages, links.parent.is_some(), links.child_count)?;
    if layout.edges.iter().all(|e| e.broken) && layout.link_edges.is_empty() {
        return None;
    }
    let mut lines = draw_graph_with(
        todo,
        links,
        &layout,
        None,
        theme,
        width,
        curved,
        PREVIEW_NAME_FLOOR,
    )?;
    for edge in layout.edges.iter().filter(|e| e.broken) {
        let cycle = Line::styled(
            format!(
                "Cycle: {} needs {}",
                todo.stages[edge.to].name, todo.stages[edge.from].name
            ),
            theme.dim(),
        );
        lines.extend(crate::theme::wrap(&cycle, width));
    }
    Some(lines)
}

fn state_label(status: WorkState) -> &'static str {
    match status {
        WorkState::NotStarted => "not started",
        WorkState::InProgress => "in progress",
        WorkState::Blocked => "blocked",
        WorkState::Done => "done",
        WorkState::Cancelled => "cancelled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(n: u8, depth: usize, open: bool) -> ItemRow {
        let id: ItemId = format!("01JZ0000000000000000000{n:03}")
            .parse()
            .expect("a valid id");
        ItemRow {
            id,
            depth,
            matched: true,
            open,
            has_children: false,
            lost: false,
        }
    }

    #[test]
    fn a_branch_starts_folded_and_hides_the_rows_below_it() {
        let rows = [
            row(1, 0, false),
            row(2, 1, false),
            row(3, 2, false),
            row(4, 0, false),
        ];
        let folded = visible(&rows, &HashSet::new());
        let ids: Vec<_> = folded.iter().map(|r| r.id).collect();
        assert_eq!(ids, [rows[0].id, rows[3].id]);
        assert_eq!(folded[0].fold, Some(false));
        assert_eq!(folded[1].fold, None);
        let expanded: HashSet<_> = [rows[0].id].into();
        let ids: Vec<_> = visible(&rows, &expanded).iter().map(|r| r.id).collect();
        assert_eq!(ids, [rows[0].id, rows[1].id, rows[3].id]);
        let expanded: HashSet<_> = [rows[0].id, rows[1].id].into();
        let shown = visible(&rows, &expanded);
        assert_eq!(shown.len(), 4);
        assert_eq!(shown[1].fold, Some(true));
        assert_eq!(shown[2].fold, None);
    }

    #[test]
    fn an_open_branch_is_never_hidden() {
        let rows = [row(1, 0, true), row(2, 1, false)];
        let shown = visible(&rows, &HashSet::new());
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].fold, Some(true));
    }

    #[test]
    fn the_sort_cycle_skips_best_without_text() {
        let mut filter = ItemFilter::default();
        let mut seen = vec![];
        for _ in 0..4 {
            filter.sort = next_sort(&filter);
            seen.push(filter.sort);
        }
        assert_eq!(
            seen,
            [
                ItemSort::Due,
                ItemSort::Updated,
                ItemSort::Title,
                ItemSort::Tree
            ]
        );
        filter.text = Some("x".into());
        assert_eq!(next_sort(&filter), ItemSort::Best);
    }

    #[test]
    fn short_dates_name_the_month() {
        let date = jiff::civil::date(2027, 1, 2);
        assert_eq!(short_date(date), "2 Jan");
    }

    fn todo_of(stages: &[(&str, &[&str])]) -> Todo {
        let stages = stages
            .iter()
            .map(|(name, needs)| {
                let mut stage = noted_core::Stage::new(name);
                stage.id = name.to_lowercase();
                stage.needs = needs.iter().map(|n| n.to_lowercase()).collect();
                stage
            })
            .collect();
        Todo::new(None, stages)
    }

    fn unlinked() -> TrackerLinks<'static> {
        TrackerLinks {
            parent: None,
            children: vec![],
            child_count: 0,
        }
    }

    fn text(lines: &[Line<'_>]) -> Vec<String> {
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn the_graph_is_drawn_exactly_where_the_drawing_fits() {
        let theme = Theme {
            ascii: false,
            no_color: false,
        };
        let todo = todo_of(&[("Quote", &[]), ("Order", &["Quote"])]);
        // Two columns of 9 cells (the row's prefix, the glyph and a name below the floor, which
        // is not shortened) and the curved rule's gap of 4.
        let lines = stage_graph(&todo, &unlinked(), &theme, 22, true).expect("22 columns fit");
        assert_eq!(text(&lines), ["  ○ Quote───▶  ○ Order"]);
        assert!(stage_graph(&todo, &unlinked(), &theme, 21, true).is_none());
        // The plain rule has a gap of 3.
        assert!(stage_graph(&todo, &unlinked(), &theme, 21, false).is_some());
        assert!(stage_graph(&todo, &unlinked(), &theme, 20, false).is_none());
    }

    #[test]
    fn long_names_are_shortened_down_to_the_floor_and_no_further() {
        let theme = Theme {
            ascii: false,
            no_color: false,
        };
        let todo = todo_of(&[
            ("Request Okta PAM OPA", &[]),
            ("Provision Slurm account", &["Request Okta PAM OPA"]),
        ]);
        let narrowest = 2 * PREVIEW_NAME_FLOOR + 4;
        let lines = stage_graph(&todo, &unlinked(), &theme, narrowest as u16, true)
            .expect("two columns at the floor fit");
        let rows = text(&lines);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].chars().count(), narrowest, "{rows:?}");
        assert!(rows[0].contains('…'), "{rows:?}");
        assert!(stage_graph(&todo, &unlinked(), &theme, narrowest as u16 - 1, true).is_none());
    }

    #[test]
    fn a_todo_with_nothing_to_connect_keeps_the_list() {
        let theme = Theme {
            ascii: false,
            no_color: false,
        };
        // No needs; a need of a stage that does not exist; a stage that needs itself.
        let plain = todo_of(&[("One", &[]), ("Two", &[])]);
        let dangling = todo_of(&[("One", &["gone"]), ("Two", &[])]);
        let own = todo_of(&[("One", &["one"]), ("Two", &[])]);
        for todo in [plain, dangling, own] {
            assert!(
                stage_graph(&todo, &unlinked(), &theme, 200, true).is_none(),
                "{todo:?}"
            );
        }
        let none = todo_of(&[]);
        assert!(stage_graph(&none, &unlinked(), &theme, 200, true).is_none());
    }

    #[test]
    fn a_cycle_is_named_under_the_graph() {
        let theme = Theme {
            ascii: false,
            no_color: false,
        };
        let todo = todo_of(&[("Build", &["Test"]), ("Test", &["Build"])]);
        let lines = stage_graph(&todo, &unlinked(), &theme, 60, true).expect("it fits");
        let rows = text(&lines);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows[0].contains('▶'), "{rows:?}");
        assert_eq!(rows[1], "Cycle: Build needs Test");
    }

    #[test]
    fn a_cycle_line_wraps_to_the_width_of_the_preview() {
        let theme = Theme {
            ascii: false,
            no_color: false,
        };
        let todo = todo_of(&[
            ("Rebuild everything", &["Test everything"]),
            ("Test everything", &["Rebuild everything"]),
        ]);
        let lines = stage_graph(&todo, &unlinked(), &theme, 30, true).expect("it fits");
        assert!(lines.len() > 2, "{:?}", text(&lines));
        assert!(lines.iter().all(|l| l.width() <= 30), "{:?}", text(&lines));
        let words: Vec<_> = text(&lines[1..])
            .join(" ")
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            words.join(" "),
            "Cycle: Rebuild everything needs Test everything"
        );
    }

    #[test]
    fn the_ascii_graph_uses_ascii_only() {
        let theme = Theme {
            ascii: true,
            no_color: false,
        };
        let todo = todo_of(&[("Quote", &[]), ("Order", &["Quote"])]);
        let lines = stage_graph(&todo, &unlinked(), &theme, 40, true).expect("it fits");
        let rows = text(&lines);
        assert!(rows.iter().all(|r| r.is_ascii()), "{rows:?}");
        assert!(rows[0].contains("->"), "{rows:?}");
    }
}
