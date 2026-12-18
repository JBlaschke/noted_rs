//! The Items query (v1.3, D40): one pure function over the index that the browser's Items page and
//! the TUI's Items view both call, and the two codecs of its filter (the address and the filter
//! line).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::Index;
use crate::id::ItemId;
use crate::index::{Entry, TodoSummary};
use crate::item::{Kind, is_tag};
use crate::todo::TodoState;

/// The derived state an item must be in; any state other than `All` leaves out notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    /// No condition on the state.
    #[default]
    All,
    /// Not done and not cancelled.
    Open,
    /// Open with a stage in progress.
    Active,
    /// Open with a blocked stage and none in progress.
    Blocked,
    /// Done.
    Done,
    /// Cancelled.
    Cancelled,
}

/// A condition on the due date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum DueFilter {
    /// No condition.
    #[default]
    #[serde(rename = "any")]
    Any,
    /// Due before today, on a todo that is neither done nor cancelled.
    #[serde(rename = "overdue")]
    Overdue,
    /// Due from today through today plus six days.
    #[serde(rename = "week")]
    ThisWeek,
    /// Has a due date.
    #[serde(rename = "dated")]
    Dated,
    /// Has no due date (notes included).
    #[serde(rename = "none")]
    Undated,
}

/// The order of the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemSort {
    /// The tree, in tree order; matches come with their ancestors.
    #[default]
    Tree,
    /// The order of `Index::search`; the tree when there is no text.
    Best,
    /// By due date, undated last, ties in tree order.
    Due,
    /// By `updated`, newest first, ties in tree order.
    Updated,
    /// By title without case, ties by id.
    Title,
}

/// The links of the Items bar: each is a filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    /// Every item (the default filter).
    All,
    /// Open todos by due date: the old Todos page.
    OpenTodos,
    /// Blocked todos by due date.
    Blocked,
    /// Overdue todos by due date.
    Overdue,
    /// Done todos by due date.
    Done,
}

/// What the Items view shows. The default shows every item in tree order.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemFilter {
    /// Titles fuzzily, then labels and body, as `Index::search`.
    #[serde(alias = "q", skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// `None` = notes and todos.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    /// Any state other than `All` leaves out notes.
    pub state: ItemState,
    /// Every one must be on the item.
    #[serde(alias = "label", skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// Todos made from this workflow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    /// A condition on the due date.
    pub due: DueFilter,
    /// The order of the rows.
    pub sort: ItemSort,
    /// Only this item and what is below it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<ItemId>,
}

/// One row of the result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemRow {
    /// The item.
    pub id: ItemId,
    /// 0 for a root of the rows; 0 for every row of a flat list.
    pub depth: usize,
    /// False: shown only because a match is below it.
    pub matched: bool,
    /// A match is below it: a front end that remembers folds opens it.
    pub open: bool,
    /// In the index, whatever the filter shows.
    pub has_children: bool,
    /// A lost item (D21) or a row below one: drawn after the others.
    pub lost: bool,
}

/// The result of [`Index::items`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemRows {
    /// The rows, at most `limit`.
    pub rows: Vec<ItemRow>,
    /// The rows with `matched` set, counted before the limit.
    pub matches: usize,
    /// Every readable item.
    pub total: usize,
    /// More rows were selected than `limit` allows.
    pub truncated: bool,
}

impl ItemState {
    /// Every state, in the order of the `[` and `]` keys.
    pub const ALL: [ItemState; 6] = [
        ItemState::Open,
        ItemState::Active,
        ItemState::Blocked,
        ItemState::Done,
        ItemState::Cancelled,
        ItemState::All,
    ];

    /// The name used in the address and the filter line, for example `open`.
    pub fn as_str(self) -> &'static str {
        match self {
            ItemState::All => "all",
            ItemState::Open => "open",
            ItemState::Active => "active",
            ItemState::Blocked => "blocked",
            ItemState::Done => "done",
            ItemState::Cancelled => "cancelled",
        }
    }

    /// The state of a name from [`ItemState::as_str`]; `None` for any other text.
    pub fn parse(name: &str) -> Option<ItemState> {
        ItemState::ALL.into_iter().find(|s| s.as_str() == name)
    }
}

impl DueFilter {
    /// Every due filter, in menu order.
    pub const ALL: [DueFilter; 5] = [
        DueFilter::Any,
        DueFilter::Overdue,
        DueFilter::ThisWeek,
        DueFilter::Dated,
        DueFilter::Undated,
    ];

    /// The name used in the address and the filter line: `any`, `overdue`, `week`, `dated`, `none`.
    pub fn as_str(self) -> &'static str {
        match self {
            DueFilter::Any => "any",
            DueFilter::Overdue => "overdue",
            DueFilter::ThisWeek => "week",
            DueFilter::Dated => "dated",
            DueFilter::Undated => "none",
        }
    }

    /// The filter of a name from [`DueFilter::as_str`]; `None` for any other text.
    pub fn parse(name: &str) -> Option<DueFilter> {
        DueFilter::ALL.into_iter().find(|d| d.as_str() == name)
    }
}

impl ItemSort {
    /// Every sort, in the order of the `z` key.
    pub const ALL: [ItemSort; 5] = [
        ItemSort::Tree,
        ItemSort::Best,
        ItemSort::Due,
        ItemSort::Updated,
        ItemSort::Title,
    ];

    /// The name used in the address and the filter line, for example `due`.
    pub fn as_str(self) -> &'static str {
        match self {
            ItemSort::Tree => "tree",
            ItemSort::Best => "best",
            ItemSort::Due => "due",
            ItemSort::Updated => "updated",
            ItemSort::Title => "title",
        }
    }

    /// The sort of a name from [`ItemSort::as_str`]; `None` for any other text.
    pub fn parse(name: &str) -> Option<ItemSort> {
        ItemSort::ALL.into_iter().find(|s| s.as_str() == name)
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Note => "note",
        Kind::Todo => "todo",
    }
}

fn parse_kind(name: &str) -> Option<Kind> {
    match name {
        "note" => Some(Kind::Note),
        "todo" => Some(Kind::Todo),
        _ => None,
    }
}

fn parse_workflow(name: &str) -> Option<String> {
    crate::path::is_slug(name).then(|| name.to_string())
}

impl ItemFilter {
    /// The filter behind one link of the Items bar.
    pub fn preset(preset: Preset) -> ItemFilter {
        let todos = |state| ItemFilter {
            kind: Some(Kind::Todo),
            state,
            sort: ItemSort::Due,
            ..ItemFilter::default()
        };
        match preset {
            Preset::All => ItemFilter::default(),
            Preset::OpenTodos => todos(ItemState::Open),
            Preset::Blocked => todos(ItemState::Blocked),
            Preset::Done => todos(ItemState::Done),
            Preset::Overdue => ItemFilter {
                due: DueFilter::Overdue,
                ..todos(ItemState::All)
            },
        }
    }

    /// No filter and the tree sort: the page shows every item. A blank text counts as none.
    pub fn is_default(&self) -> bool {
        self.text_in_use().is_none()
            && self.kind.is_none()
            && self.state == ItemState::All
            && self.labels.is_empty()
            && self.workflow.is_none()
            && self.due == DueFilter::Any
            && self.sort == ItemSort::Tree
            && self.root.is_none()
    }

    /// The text that selects (trimmed), or `None` when it is absent or blank.
    fn text_in_use(&self) -> Option<&str> {
        self.text
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
    }

    /// Whether any condition selects rows (`sort` and `root` do not).
    fn narrows(&self) -> bool {
        self.text_in_use().is_some()
            || self.kind.is_some()
            || self.state != ItemState::All
            || !self.labels.is_empty()
            || self.workflow.is_some()
            || self.due != DueFilter::Any
    }

    /// Reads the raw query string of `/items` (what follows the `?`): `q`, `kind`, `state`,
    /// `label` (repeated), `workflow`, `due`, `sort`, `root`. Keys and values are percent-decoded
    /// (`+` is a space). An unknown key, an unknown or empty value, a malformed label and a pair
    /// with a malformed percent escape are ignored; it never fails. `labels` comes out sorted
    /// and without repeats.
    pub fn from_query(query: &str) -> ItemFilter {
        let mut filter = ItemFilter::default();
        let query = query.strip_prefix('?').unwrap_or(query);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let (Some(key), Some(value)) = (percent_decode(key), percent_decode(value)) else {
                continue;
            };
            match key.as_str() {
                "q" => filter.text = Some(value).filter(|v| !v.is_empty()),
                "kind" => filter.kind = parse_kind(&value).or(filter.kind),
                "state" => filter.state = ItemState::parse(&value).unwrap_or(filter.state),
                "label" if is_tag(&value) => filter.labels.push(value),
                "workflow" => filter.workflow = parse_workflow(&value).or(filter.workflow),
                "due" => filter.due = DueFilter::parse(&value).unwrap_or(filter.due),
                "sort" => filter.sort = ItemSort::parse(&value).unwrap_or(filter.sort),
                "root" => filter.root = value.parse().ok().or(filter.root),
                _ => {}
            }
        }
        filter.labels.sort();
        filter.labels.dedup();
        filter
    }

    /// The query string of `/items` without the leading `?`: only what differs from the default,
    /// in the order `q`, `kind`, `state`, `label` (sorted), `workflow`, `due`, `sort`, `root`,
    /// percent-encoded. The default gives the empty string.
    pub fn to_query(&self) -> String {
        let mut pairs: Vec<(&str, String)> = Vec::new();
        if let Some(text) = self.text.as_deref().filter(|t| !t.is_empty()) {
            pairs.push(("q", text.to_string()));
        }
        if let Some(kind) = self.kind {
            pairs.push(("kind", kind_name(kind).into()));
        }
        if self.state != ItemState::All {
            pairs.push(("state", self.state.as_str().into()));
        }
        for label in sorted_labels(&self.labels) {
            pairs.push(("label", label));
        }
        if let Some(workflow) = &self.workflow {
            pairs.push(("workflow", workflow.clone()));
        }
        if self.due != DueFilter::Any {
            pairs.push(("due", self.due.as_str().into()));
        }
        if self.sort != ItemSort::Tree {
            pairs.push(("sort", self.sort.as_str().into()));
        }
        if let Some(root) = self.root {
            pairs.push(("root", root.to_string()));
        }
        pairs
            .iter()
            .map(|(key, value)| format!("{key}={}", percent_encode(value)))
            .collect::<Vec<_>>()
            .join("&")
    }

    /// Reads the TUI's filter line: free text, `kind:`, `state:`, `#label`, `workflow:`, `due:`,
    /// `sort:`, separated by white space. A double-quoted part is free text (`\"` and `\\` escape
    /// inside it). A token with another `key:` is free text; a known key with an unknown value and
    /// a malformed `#label` are ignored. Keys and enum values may be typed in any case. `root` has
    /// no word.
    pub fn from_words(words: &str) -> ItemFilter {
        let mut filter = ItemFilter::default();
        let mut text: Vec<String> = Vec::new();
        let mut rest = words;
        loop {
            rest = rest.trim_start();
            let Some(first) = rest.chars().next() else {
                break;
            };
            if first == '"' {
                let (quoted, after) = take_quoted(&rest[1..]);
                if !quoted.is_empty() {
                    text.push(quoted);
                }
                rest = after;
                continue;
            }
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let (token, after) = rest.split_at(end);
            rest = after;
            if let Some(label) = token.strip_prefix('#') {
                if is_tag(label) {
                    filter.labels.push(label.to_string());
                }
            } else if let Some((key, value)) = token.split_once(':') {
                let (key, value) = (key.to_lowercase(), value.to_lowercase());
                match key.as_str() {
                    "kind" => filter.kind = parse_kind(&value).or(filter.kind),
                    "state" => filter.state = ItemState::parse(&value).unwrap_or(filter.state),
                    "workflow" => filter.workflow = parse_workflow(&value).or(filter.workflow),
                    "due" => filter.due = DueFilter::parse(&value).unwrap_or(filter.due),
                    "sort" => filter.sort = ItemSort::parse(&value).unwrap_or(filter.sort),
                    _ => text.push(token.to_string()),
                }
            } else {
                text.push(token.to_string());
            }
        }
        filter.text = Some(text.join(" ")).filter(|t| !t.is_empty());
        filter.labels.sort();
        filter.labels.dedup();
        filter
    }

    /// The filter line of this filter, in the order of [`ItemFilter::from_words`]'s list and only
    /// what differs from the default. The text is in double quotes when a bare word would be read
    /// as something else: it holds `:` or `"`, a word starts with `#`, or its white space is not
    /// single spaces. `root` has no word and is left out.
    pub fn to_words(&self) -> String {
        let mut words: Vec<String> = Vec::new();
        if let Some(text) = self.text.as_deref().filter(|t| !t.is_empty()) {
            let bare = text.split(' ').all(|word| {
                !word.is_empty()
                    && !word.contains(char::is_whitespace)
                    && !word.contains([':', '"'])
                    && !word.starts_with('#')
            });
            if bare {
                words.push(text.to_string());
            } else {
                words.push(format!(
                    "\"{}\"",
                    text.replace('\\', "\\\\").replace('"', "\\\"")
                ));
            }
        }
        if let Some(kind) = self.kind {
            words.push(format!("kind:{}", kind_name(kind)));
        }
        if self.state != ItemState::All {
            words.push(format!("state:{}", self.state.as_str()));
        }
        words.extend(
            sorted_labels(&self.labels)
                .into_iter()
                .map(|l| format!("#{l}")),
        );
        if let Some(workflow) = &self.workflow {
            words.push(format!("workflow:{workflow}"));
        }
        if self.due != DueFilter::Any {
            words.push(format!("due:{}", self.due.as_str()));
        }
        if self.sort != ItemSort::Tree {
            words.push(format!("sort:{}", self.sort.as_str()));
        }
        words.join(" ")
    }
}

fn sorted_labels(labels: &[String]) -> Vec<String> {
    let mut labels = labels.to_vec();
    labels.sort();
    labels.dedup();
    labels
}

/// Reads up to the closing quote of a quoted part; returns its text and what follows the quote.
fn take_quoted(s: &str) -> (String, &str) {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return (out, &s[i + 1..]),
            '\\' => match chars.clone().next() {
                Some((_, next @ ('"' | '\\'))) => {
                    out.push(next);
                    chars.next();
                }
                _ => out.push('\\'),
            },
            c => out.push(c),
        }
    }
    (out, "")
}

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Decodes `%XX` and `+`; `None` for a malformed escape or bytes that are not UTF-8.
fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let digit = |at: usize| bytes.get(at).and_then(|b| (*b as char).to_digit(16));
                out.push((digit(i + 1)? * 16 + digit(i + 2)?) as u8);
                i += 2;
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

impl Index {
    /// The rows of the Items view for `filter` (see DESIGN.md §5.4 "index/items.rs (v1.3)").
    /// Pure: it reads the index and `today` and nothing else. `limit` bounds the rows.
    pub fn items(&self, filter: &ItemFilter, today: jiff::civil::Date, limit: usize) -> ItemRows {
        query(self, filter, today, limit)
    }
}

/// An item of the walk in tree order.
struct Node {
    id: ItemId,
    depth: usize,
    lost: bool,
    parent: Option<usize>,
}

/// The items to consider, in tree order (roots, then lost items with what is below them), or
/// those of the subtree of `root`; nothing when `root` names no item.
fn walk(index: &Index, root: Option<ItemId>) -> Vec<Node> {
    struct Pending {
        id: ItemId,
        depth: usize,
        lost: bool,
        parent: Option<usize>,
    }
    let start = |id, lost| Pending {
        id,
        depth: 0,
        lost,
        parent: None,
    };
    let mut stack: Vec<Pending> = match root {
        Some(root) if index.get(&root).is_some() => {
            let top = index.ancestors(&root).first().copied().unwrap_or(root);
            let lost = index.lost().binary_search(&top).is_ok();
            vec![start(root, lost)]
        }
        Some(_) => return Vec::new(),
        None => index
            .roots()
            .iter()
            .map(|&id| start(id, false))
            .chain(index.lost().iter().map(|&id| start(id, true)))
            .rev()
            .collect(),
    };
    let mut nodes = Vec::with_capacity(index.entries.len());
    while let Some(pending) = stack.pop() {
        let at = nodes.len();
        for &child in index.children(&pending.id).iter().rev() {
            stack.push(Pending {
                id: child,
                depth: pending.depth + 1,
                lost: pending.lost,
                parent: Some(at),
            });
        }
        nodes.push(Node {
            id: pending.id,
            depth: pending.depth,
            lost: pending.lost,
            parent: pending.parent,
        });
    }
    nodes
}

/// Every condition except the text.
fn passes(filter: &ItemFilter, entry: &Entry, today: jiff::civil::Date) -> bool {
    if filter.kind.is_some_and(|kind| entry.kind != kind) {
        return false;
    }
    if !filter.labels.iter().all(|l| entry.tags.contains(l)) {
        return false;
    }
    let todo = entry.todo.as_ref();
    if filter.state != ItemState::All && !todo.is_some_and(|t| state_is(filter.state, t)) {
        return false;
    }
    if let Some(workflow) = &filter.workflow
        && todo.and_then(|t| t.workflow.as_ref()) != Some(workflow)
    {
        return false;
    }
    let due = todo.and_then(|t| t.due);
    match filter.due {
        DueFilter::Any => true,
        DueFilter::Overdue => {
            todo.is_some_and(|t| t.state == TodoState::Open) && due.is_some_and(|d| d < today)
        }
        DueFilter::ThisWeek => {
            let end = today
                .checked_add(jiff::Span::new().days(6))
                .unwrap_or(jiff::civil::Date::MAX);
            due.is_some_and(|d| today <= d && d <= end)
        }
        DueFilter::Dated => due.is_some(),
        DueFilter::Undated => due.is_none(),
    }
}

fn state_is(state: ItemState, todo: &TodoSummary) -> bool {
    match state {
        ItemState::All => true,
        ItemState::Open => todo.state == TodoState::Open,
        ItemState::Active => todo.active,
        ItemState::Blocked => todo.blocked,
        ItemState::Done => todo.state == TodoState::Done,
        ItemState::Cancelled => todo.state == TodoState::Cancelled,
    }
}

fn query(index: &Index, filter: &ItemFilter, today: jiff::civil::Date, limit: usize) -> ItemRows {
    let total = index.entries.len();
    let nodes = walk(index, filter.root);
    let hits: Option<Vec<ItemId>> = filter.text_in_use().map(|text| {
        index
            .search(text, usize::MAX)
            .into_iter()
            .map(|hit| hit.id)
            .collect()
    });
    let hit_set: Option<HashSet<ItemId>> = hits.as_ref().map(|h| h.iter().copied().collect());
    let matched: Vec<bool> = nodes
        .iter()
        .map(|node| {
            hit_set.as_ref().is_none_or(|set| set.contains(&node.id))
                && index
                    .get(&node.id)
                    .is_some_and(|entry| passes(filter, entry, today))
        })
        .collect();
    let matches = matched.iter().filter(|m| **m).count();

    let row = |i: usize, depth: usize, matched: bool, open: bool| ItemRow {
        id: nodes[i].id,
        depth,
        matched,
        open,
        has_children: !index.children(&nodes[i].id).is_empty(),
        lost: nodes[i].lost,
    };
    let flat = |order: Vec<usize>| -> Vec<ItemRow> {
        order.into_iter().map(|i| row(i, 0, true, false)).collect()
    };
    let selected: Vec<usize> = (0..nodes.len()).filter(|&i| matched[i]).collect();

    let mut rows = match filter.sort {
        ItemSort::Tree => tree_rows(filter, &nodes, &matched, row),
        ItemSort::Best => match &hits {
            None => tree_rows(filter, &nodes, &matched, row),
            Some(hits) => {
                let at: HashMap<ItemId, usize> = nodes
                    .iter()
                    .enumerate()
                    .map(|(i, node)| (node.id, i))
                    .collect();
                flat(
                    hits.iter()
                        .filter_map(|id| at.get(id).copied())
                        .filter(|&i| matched[i])
                        .collect(),
                )
            }
        },
        ItemSort::Due => {
            let mut order = selected;
            let due = |i: usize| index.get(&nodes[i].id).and_then(|e| e.todo.as_ref()?.due);
            order.sort_by_key(|&i| (due(i).is_none(), due(i)));
            flat(order)
        }
        ItemSort::Updated => {
            let mut order = selected;
            let updated = |i: usize| index.get(&nodes[i].id).map(|e| e.updated);
            order.sort_by_key(|&i| std::cmp::Reverse(updated(i)));
            flat(order)
        }
        ItemSort::Title => {
            let mut order = selected;
            order.sort_by_cached_key(|&i| {
                let title = index
                    .get(&nodes[i].id)
                    .map_or_else(String::new, |e| e.title.to_lowercase());
                (title, nodes[i].id)
            });
            flat(order)
        }
    };
    let truncated = rows.len() > limit;
    rows.truncate(limit);
    ItemRows {
        rows,
        matches,
        total,
        truncated,
    }
}

/// The rows of the tree sort: every node without a condition, else the matches with their
/// ancestors (unmatched rows, open) and every branch that holds a match open.
fn tree_rows(
    filter: &ItemFilter,
    nodes: &[Node],
    matched: &[bool],
    row: impl Fn(usize, usize, bool, bool) -> ItemRow,
) -> Vec<ItemRow> {
    if !filter.narrows() {
        return (0..nodes.len())
            .filter(|&i| matched[i])
            .map(|i| row(i, nodes[i].depth, true, false))
            .collect();
    }
    let mut below = vec![false; nodes.len()];
    for i in (0..nodes.len()).rev() {
        if (matched[i] || below[i])
            && let Some(parent) = nodes[i].parent
        {
            below[parent] = true;
        }
    }
    (0..nodes.len())
        .filter(|&i| matched[i] || below[i])
        .map(|i| row(i, nodes[i].depth, matched[i], below[i]))
        .collect()
}
