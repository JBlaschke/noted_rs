//! The stage page `GET` and `POST /items/{id}/workflow` and its preview (§10.2 "Stage page", D47).
//!
//! The page is the workflow editor of D42 over the stages of one todo: its form has the fields
//! that `js/dag.js` binds, and the script's gestures only edit that form. Every save is one
//! `ops::replace_stages` call that carries the item's `hash` as the page showed it; a stale save
//! draws the page again with the draft, and nothing typed is lost. Without a script each action
//! posts the whole form and the page is drawn again from it.

use super::dag::{self, DagNode};
use super::item::{Issue, id, load, page, redirect};
use crate::app::AppState;
use crate::auth::{CsrfForm, SignedIn};
use crate::pages::layout::{self, PageError, Tab};
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use maud::{Html, html};
use noted_core::graph::{self, Node};
use noted_core::limits::GRAPH_MAX_NODES;
use noted_core::ops::{self, OpError, StageDraft};
use noted_core::{Expect, Hash, Item, ItemId, Problem, Stage, StageStatus, Todo};
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeSet, HashMap, HashSet};

/// The fields of the stage page's form: one `stage_name`, `stage_key` and `stage_id` per card,
/// one `need` per ticked prerequisite, one `was` per stage that the page drew and one `drop` per
/// stage whose history the author agreed to lose. A card with an empty name is a card the author
/// took away.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StageForm {
    /// The hash of the item that the page showed.
    #[serde(default)]
    hash: Option<String>,
    /// The ids of the stages that the page drew, so that a stale save can tell a stage that was
    /// added elsewhere from one that the author removed.
    #[serde(default)]
    was: Vec<String>,
    /// The stage names, in the order of the cards.
    #[serde(default)]
    stage_name: Vec<String>,
    /// The id of the stage of each card, or empty for a new one.
    #[serde(default)]
    stage_id: Vec<String>,
    /// The key of each card: the stage id, or one that the page made (`row-N`, `new-N`, `new`
    /// for the blank card), unique in the form.
    #[serde(default)]
    stage_key: Vec<String>,
    /// The needs, each `KEY:KEY2`: the card `KEY` needs the card `KEY2`.
    #[serde(default)]
    need: Vec<String>,
    /// Whether the form carries the needs of every card; without it the needs stay.
    #[serde(default, deserialize_with = "flag")]
    needs_present: bool,
    /// The button that posted the form: `up`, `down`, `remove`, `add` or `draw` draw the page
    /// again; nothing (Save) writes.
    #[serde(default)]
    action: Option<String>,
    /// The stages whose status or note the author agreed to lose.
    #[serde(default)]
    drop: Vec<String>,
}

/// The query of a row button: the key of the card that it acts on.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RowQuery {
    #[serde(default)]
    row: Option<String>,
}

// The contract writes `needs_present=1`; serde_html_form reads a bool only from `true` and `on`.
fn flag<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    let text = String::deserialize(deserializer)?;
    Ok(matches!(text.as_str(), "1" | "true" | "on"))
}

/// The key of the blank card after the last one.
const ADD_KEY: &str = "new";

const STALE: &str = "This todo changed after you opened this page. Your draft is shown with those changes; check it and save again";

/// Which of the form's parallel fields reach a card: a form that was refused is drawn as it
/// came, missing controls included, so a retry never turns a missing id into a new stage.
#[derive(Clone, Copy)]
struct Has {
    id: bool,
    key: bool,
    name: bool,
}

const ALL: Has = Has {
    id: true,
    key: true,
    name: true,
};

/// One card of the draft: what the form holds for a stage, saved or not.
struct Row {
    key: String,
    id: String,
    name: String,
    needs: Vec<String>,
    has: Has,
    /// Another writer added this stage after the page was drawn.
    elsewhere: bool,
    /// What the item holds now for a stage whose draft differs (a stale save).
    now: Option<String>,
    /// The field that a refused save names (`name` or `needs`).
    invalid: Option<&'static str>,
}

impl Row {
    fn blank() -> Self {
        Self {
            key: ADD_KEY.to_owned(),
            id: String::new(),
            name: String::new(),
            needs: Vec::new(),
            has: ALL,
            elsewhere: false,
            now: None,
            invalid: None,
        }
    }

    fn named(&self) -> bool {
        is_named(&self.name)
    }
}

/// Whether a posted name makes its row a stage: a row without one is a stage that goes.
fn is_named(name: &str) -> bool {
    !name.trim().is_empty()
}

/// The most rows that a form may carry at all: the stages that it names, `GRAPH_MAX_NODES` at
/// most, and as many rows again that have no name (a script blanks the row of a stored stage to
/// remove it). A post of more is not one that a page of ours makes and is not drawn again.
const MAX_ROWS: usize = 2 * GRAPH_MAX_NODES;

/// The cards of a form as the page draws them, and the blank card that follows them.
struct Draft {
    rows: Vec<Row>,
    add: Row,
    add_posted: bool,
    /// The blank card came back with a name: it is a stage of the draft now.
    blank_named: bool,
}

enum Action {
    Save,
    Up,
    Down,
    Remove,
    Add,
    Draw,
}

impl Action {
    fn parse(raw: Option<&str>) -> Option<Self> {
        Some(match raw.unwrap_or_default() {
            "" | "save" => Self::Save,
            "up" => Self::Up,
            "down" => Self::Down,
            "remove" => Self::Remove,
            "add" => Self::Add,
            "draw" => Self::Draw,
            _ => return None,
        })
    }
}

enum Unfit {
    /// A request that the page's own buttons never send.
    Bad(&'static str),
    /// The last stage cannot go.
    Last,
    /// The draft holds the most stages that the page draws.
    Full,
}

/// The sentence for a draft that names more stages than the page draws a graph for.
fn too_many_stages(named: usize) -> Option<String> {
    (named > GRAPH_MAX_NODES).then(|| {
        format!(
            "the stage form holds at most {GRAPH_MAX_NODES} stages; this one has {named}: remove {} before you save",
            named - GRAPH_MAX_NODES
        )
    })
}

fn full_sentence(named: usize) -> String {
    format!(
        "the stage page holds at most {GRAPH_MAX_NODES} stages and this draft has {named}: remove one to add another"
    )
}

fn unique(wanted: String, used: &HashSet<String>) -> String {
    let mut key = wanted.clone();
    let mut n = 2;
    while used.contains(&key) {
        key = format!("{wanted}-{n}");
        n += 1;
    }
    key
}

fn shorten(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    text.chars().take(width - 1).chain(['…']).collect()
}

fn glyph(status: StageStatus) -> &'static str {
    match status {
        StageStatus::NotStarted => "○",
        StageStatus::InProgress => "◐",
        StageStatus::Blocked => "⊘",
        StageStatus::Done => "●",
        StageStatus::Skipped => "⊖",
    }
}

fn has_note(stage: &Stage) -> bool {
    stage.note.as_deref().is_some_and(|n| !n.trim().is_empty())
}

/// Whether a stage carries something that is lost when it goes.
fn has_history(stage: &Stage) -> bool {
    stage.status != StageStatus::NotStarted || has_note(stage)
}

/// How a sentence calls a stage: by its name, or, for one that is stored without, by what it is.
fn called(stage: &Stage) -> String {
    let name = stage.name.trim();
    if name.is_empty() {
        "the stage with no name".to_owned()
    } else {
        name.to_owned()
    }
}

/// What a stage holds, as the words of "which …".
fn holds(stage: &Stage) -> String {
    let status = (stage.status != StageStatus::NotStarted)
        .then(|| layout::stage_words(stage.status).to_lowercase());
    match (status, has_note(stage)) {
        (Some(status), true) => format!("is {status} and has a note"),
        (Some(status), false) => format!("is {status}"),
        (None, _) => "has a note".to_owned(),
    }
}

impl StageForm {
    /// The form of the page as it is first drawn: the stages of the todo as stored.
    fn from_todo(todo: &Todo, hash: Hash) -> Self {
        let keys = keys_of(todo);
        let key_of: HashMap<&str, &str> = todo
            .stages
            .iter()
            .zip(&keys)
            .map(|(s, key)| (s.id.as_str(), key.as_str()))
            .collect();
        Self {
            hash: Some(hash.to_string()),
            was: todo.stages.iter().map(|s| s.id.clone()).collect(),
            stage_name: todo.stages.iter().map(|s| s.name.clone()).collect(),
            stage_id: todo.stages.iter().map(|s| s.id.clone()).collect(),
            stage_key: keys.clone(),
            need: todo
                .stages
                .iter()
                .zip(&keys)
                .flat_map(|(stage, key)| {
                    let key_of = &key_of;
                    stage.needs.iter().filter_map(move |need| {
                        Some(format!("{key}:{}", key_of.get(need.as_str())?))
                    })
                })
                .collect(),
            needs_present: true,
            action: None,
            drop: Vec::new(),
        }
    }

    /// The stages that the form names: a row with no name, the blank card that ends the page's
    /// own form or the row that a script blanked to remove a stage, is not one.
    fn named(&self) -> usize {
        self.stage_name.iter().filter(|name| is_named(name)).count()
    }

    /// The most stages a draft may name: the graph cannot draw more, and every card offers a
    /// chip for every other. The rows that name none do not count, whatever their number.
    fn too_big(&self) -> Option<String> {
        too_many_stages(self.named())
    }

    /// A form with more rows than a page of ours posts, whatever it names. It is refused before
    /// anything is built from it, so that no post makes the page draw an unbounded form.
    fn too_long(&self) -> Option<String> {
        let rows = self.posted();
        (rows > MAX_ROWS).then(|| {
            format!(
                "the stage form carries at most {MAX_ROWS} rows; this one has {rows}: reload the page and make the changes again"
            )
        })
    }

    /// A form that the page never draws: a key that two cards share, or a need that names a key
    /// that no card has. The sentences are the Workflows page's.
    fn malformed(&self) -> Option<String> {
        let mut keys: HashSet<&str> = HashSet::new();
        for i in 0..self.posted() {
            let key = [self.stage_key.get(i), self.stage_id.get(i)]
                .into_iter()
                .flatten()
                .find(|key| !key.is_empty());
            if let Some(key) = key
                && !keys.insert(key)
            {
                return Some(format!("repeated stage key {key}"));
            }
        }
        if !self.needs_present {
            return None;
        }
        self.need
            .iter()
            .find(|need| {
                !need
                    .split_once(':')
                    .is_some_and(|(from, to)| keys.contains(from) && keys.contains(to))
            })
            .map(|need| format!("unknown stage key in need {need:?}"))
    }

    fn posted(&self) -> usize {
        [
            self.stage_name.len(),
            self.stage_id.len(),
            self.stage_key.len(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0)
    }

    /// The cards of the draft, whatever the form holds: a need that cannot be drawn is dropped
    /// and a key that cannot stay is made again. `stored` gives the needs of a form that
    /// carries none.
    fn draft(&self, stored: Option<&Todo>) -> Draft {
        let count = self.posted();
        let mut used: HashSet<String> = HashSet::new();
        let mut renamed: HashMap<String, String> = HashMap::new();
        let mut rows = Vec::with_capacity(count);
        let mut add: Option<Row> = None;
        let mut blank_named = false;
        for i in 0..count {
            let id = self.stage_id.get(i).cloned().unwrap_or_default();
            let submitted = match self.stage_key.get(i).filter(|k| !k.is_empty()) {
                Some(key) => key.clone(),
                None => id.clone(),
            };
            let mut row = Row {
                key: String::new(),
                id,
                name: self.stage_name.get(i).cloned().unwrap_or_default(),
                needs: Vec::new(),
                has: Has {
                    id: i < self.stage_id.len(),
                    key: i < self.stage_key.len(),
                    name: i < self.stage_name.len(),
                },
                elsewhere: false,
                now: None,
                invalid: None,
            };
            // The blank card keeps its key for the next blank card: a named one gets its own.
            let taken = submitted == ADD_KEY && row.named();
            blank_named |= taken;
            let wanted = if submitted.is_empty() {
                format!("row-{i}")
            } else if submitted.contains(':') || taken {
                format!("new-{i}")
            } else {
                submitted.clone()
            };
            row.key = unique(wanted, &used);
            used.insert(row.key.clone());
            if !submitted.is_empty() {
                renamed.entry(submitted).or_insert_with(|| row.key.clone());
            }
            if row.key == ADD_KEY && !row.named() && add.is_none() {
                add = Some(row);
            } else {
                rows.push(row);
            }
        }
        let add_posted = add.is_some();
        let add = add.unwrap_or_else(Row::blank);
        if self.needs_present {
            let mut seen = HashSet::new();
            for need in &self.need {
                let Some((from, to)) = need.split_once(':') else {
                    continue;
                };
                let (Some(from), Some(to)) = (renamed.get(from), renamed.get(to)) else {
                    continue;
                };
                if from == to || !seen.insert((from.clone(), to.clone())) {
                    continue;
                }
                if let Some(row) = rows.iter_mut().find(|r| &r.key == from) {
                    row.needs.push(to.clone());
                }
            }
        } else if let Some(stored) = stored {
            let key_of: HashMap<String, String> = rows
                .iter()
                .filter(|r| !r.id.is_empty())
                .map(|r| (r.id.clone(), r.key.clone()))
                .collect();
            for row in rows.iter_mut().filter(|r| !r.id.is_empty()) {
                let Some(old) = stored.stage(&row.id) else {
                    continue;
                };
                row.needs = old
                    .needs
                    .iter()
                    .filter_map(|n| key_of.get(n))
                    .filter(|key| **key != row.key)
                    .cloned()
                    .collect();
            }
        }
        Draft {
            rows,
            add,
            add_posted,
            blank_named,
        }
    }
}

/// The ids of `draft` that keep their order relative to `stored` (a longest common subsequence),
/// so that one stage that moved is the only one that is named as moved.
fn keeping_place<'a>(draft: &[&'a str], stored: &[&str]) -> HashSet<&'a str> {
    let (n, m) = (draft.len(), stored.len());
    let mut len = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            len[i][j] = if draft[i] == stored[j] {
                len[i + 1][j + 1] + 1
            } else {
                len[i + 1][j].max(len[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut kept = HashSet::new();
    while i < n && j < m {
        if draft[i] == stored[j] {
            kept.insert(draft[i]);
            i += 1;
            j += 1;
        } else if len[i + 1][j] >= len[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    kept
}

/// The key of each stage of a todo on the page: its id, unless a key of the page's own could be
/// mistaken for it.
fn keys_of(todo: &Todo) -> Vec<String> {
    todo.stages
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let plain = s.id != ADD_KEY
                && !s.id.starts_with("row-")
                && !s.id.starts_with("new-")
                && !s.id.contains(':');
            if plain {
                s.id.clone()
            } else {
                format!("row-{i}")
            }
        })
        .collect()
}

impl Draft {
    /// The cards that are stages of the draft: the ones with a name.
    fn live(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|row| row.named())
    }

    /// Whether the draft names as many stages as the page draws: no blank card, no new stage.
    fn full(&self) -> bool {
        self.live().count() >= GRAPH_MAX_NODES
    }

    /// What a row button or the add button does to the draft.
    fn apply(&mut self, action: &Action, row: Option<&str>) -> Result<(), Unfit> {
        let at = || {
            let key = row.ok_or(Unfit::Bad("a row button names its stage"))?;
            self.rows
                .iter()
                .position(|r| r.key == key)
                .ok_or(Unfit::Bad("no such stage on the page"))
        };
        match action {
            Action::Save | Action::Draw => {}
            Action::Add => {
                if self.full() {
                    return Err(Unfit::Full);
                }
                if !self.blank_named {
                    let used: HashSet<&str> = self
                        .rows
                        .iter()
                        .chain([&self.add])
                        .map(|r| r.key.as_str())
                        .collect();
                    let key = (1..)
                        .map(|n| format!("new-{n}"))
                        .find(|key| !used.contains(key.as_str()))
                        .unwrap_or_default();
                    self.rows.push(Row {
                        key,
                        name: "New stage".to_owned(),
                        ..Row::blank()
                    });
                }
            }
            Action::Up => {
                let at = at()?;
                if at > 0 {
                    self.rows.swap(at - 1, at);
                }
            }
            Action::Down => {
                let at = at()?;
                if at + 1 < self.rows.len() {
                    self.rows.swap(at, at + 1);
                }
            }
            Action::Remove => {
                let at = at()?;
                if self.rows[at].named() && self.live().count() < 2 {
                    return Err(Unfit::Last);
                }
                let gone = self.rows.remove(at).key;
                for row in &mut self.rows {
                    row.needs.retain(|need| *need != gone);
                }
            }
        }
        Ok(())
    }

    /// The cards of stages that no longer exist, taken out and named by what the author typed
    /// (a stale save). Needs on them go with them.
    fn leave_out(&mut self, todo: &Todo) -> Vec<String> {
        let gone: Vec<(String, String)> = self
            .rows
            .iter()
            .filter(|r| !r.id.is_empty() && todo.stage(&r.id).is_none())
            .map(|r| (r.key.clone(), r.name.trim().to_owned()))
            .collect();
        let keys: HashSet<&str> = gone.iter().map(|(key, _)| key.as_str()).collect();
        self.rows.retain(|r| !keys.contains(r.key.as_str()));
        for row in &mut self.rows {
            row.needs.retain(|need| !keys.contains(need.as_str()));
        }
        gone.into_iter()
            .map(|(key, name)| if name.is_empty() { key } else { name })
            .collect()
    }

    /// The stages that the item has, that the author never saw (not in `was`) and that the draft
    /// does not hold: they come back as cards, so that saving cannot drop what nobody saw.
    /// Returns their ids.
    fn put_back(&mut self, todo: &Todo, was: &[String]) -> Vec<String> {
        let held: HashSet<String> = self.rows.iter().map(|r| r.id.clone()).collect();
        let mut used: HashSet<String> = self
            .rows
            .iter()
            .chain([&self.add])
            .map(|r| r.key.clone())
            .collect();
        let mut back = Vec::new();
        for stage in &todo.stages {
            if was.contains(&stage.id) || held.contains(&stage.id) {
                continue;
            }
            let key = unique(stage.id.clone(), &used);
            used.insert(key.clone());
            self.rows.push(Row {
                key,
                id: stage.id.clone(),
                name: stage.name.clone(),
                needs: Vec::new(),
                has: ALL,
                elsewhere: true,
                now: None,
                invalid: None,
            });
            back.push(stage.id.clone());
        }
        let key_of: HashMap<String, String> = self
            .rows
            .iter()
            .filter(|r| !r.id.is_empty())
            .map(|r| (r.id.clone(), r.key.clone()))
            .collect();
        for row in self.rows.iter_mut().filter(|r| r.elsewhere) {
            let Some(stage) = todo.stage(&row.id) else {
                continue;
            };
            row.needs = stage
                .needs
                .iter()
                .filter_map(|need| key_of.get(need))
                .filter(|key| **key != row.key)
                .cloned()
                .collect();
        }
        back
    }

    /// Marks each kept card whose name, needs or place differ from the stage as the item has it
    /// now (a stale save), whoever made the difference: the draft stays as typed and saving it
    /// writes it over what the card names. Returns how many cards are marked.
    fn mark_differences(&mut self, todo: &Todo) -> usize {
        let kept: Vec<usize> = (0..self.rows.len())
            .filter(|&i| {
                let row = &self.rows[i];
                row.named() && !row.elsewhere && todo.stage(&row.id).is_some()
            })
            .collect();
        let live: HashMap<&str, &Row> = self
            .rows
            .iter()
            .filter(|r| r.named())
            .map(|r| (r.key.as_str(), r))
            .collect();
        let held: HashSet<&str> = live
            .values()
            .filter(|r| todo.stage(&r.id).is_some())
            .map(|r| r.id.as_str())
            .collect();
        let draft_order: Vec<&str> = kept.iter().map(|&i| self.rows[i].id.as_str()).collect();
        let stored_order: Vec<&str> = todo
            .stages
            .iter()
            .map(|s| s.id.as_str())
            .filter(|id| draft_order.contains(id))
            .collect();
        let in_place = keeping_place(&draft_order, &stored_order);
        let mut marks: Vec<(usize, String)> = Vec::new();
        for &i in &kept {
            let row = &self.rows[i];
            let Some(stage) = todo.stage(&row.id) else {
                continue;
            };
            let mut parts: Vec<String> = Vec::new();
            if row.name.trim() != stage.name.trim() {
                let name = stage.name.trim();
                parts.push(format!(
                    "named {}",
                    if name.is_empty() { "(no name)" } else { name }
                ));
            }
            let wanted: BTreeSet<String> = row
                .needs
                .iter()
                .filter_map(|key| live.get(key.as_str()))
                .map(|r| {
                    if held.contains(r.id.as_str()) {
                        r.id.clone()
                    } else {
                        format!("new:{}", r.key)
                    }
                })
                .collect();
            let stored: BTreeSet<String> = stage
                .needs
                .iter()
                .filter(|need| held.contains(need.as_str()))
                .cloned()
                .collect();
            if wanted != stored {
                let names: Vec<&str> = stage
                    .needs
                    .iter()
                    .filter_map(|need| todo.stage(need))
                    .map(|s| s.name.trim())
                    .collect();
                parts.push(if names.is_empty() {
                    "needs none".to_owned()
                } else {
                    format!("needs {}", names.join(", "))
                });
            }
            if !in_place.contains(row.id.as_str())
                && let Some(place) = todo.stages.iter().position(|s| s.id == row.id)
            {
                parts.push(format!("place {}", place + 1));
            }
            if !parts.is_empty() {
                marks.push((i, parts.join(" · ")));
            }
        }
        let count = marks.len();
        for (i, now) in marks {
            self.rows[i].now = Some(now);
        }
        count
    }

    /// The refusal of the op in the page's words, with the field that it names marked on its
    /// card. The op names a stage by its place in the write (`todo.stages[N].FIELD`), which is
    /// the Nth card with a name; the page calls it by the number on the card.
    fn explain(&mut self, problems: &[Problem]) -> String {
        let mut said = Vec::new();
        for problem in problems {
            let Some((place, field)) = stage_field(&problem.key) else {
                said.push(problem.to_string());
                continue;
            };
            let Some(at) = (0..self.rows.len())
                .filter(|&i| self.rows[i].named())
                .nth(place)
            else {
                said.push(problem.message.clone());
                continue;
            };
            let row = &mut self.rows[at];
            let shown: String = row.name.split_whitespace().collect::<Vec<_>>().join(" ");
            let shown = if shown.chars().count() > 40 {
                format!("{}…", shown.chars().take(40).collect::<String>())
            } else {
                shown
            };
            let lead = format!("Stage {} ({shown}): ", at + 1);
            match field {
                "name" => {
                    row.invalid = Some("name");
                    said.push(format!("{lead}name: {}", problem.message));
                }
                "needs" => {
                    row.invalid = Some("needs");
                    said.push(format!("{lead}{}", problem.message));
                }
                _ => said.push(format!("{lead}{}", problem.message)),
            }
        }
        said.join("; ")
    }

    /// The write that the draft asks for: one draft per stage with a name.
    fn drafts(&self) -> Vec<StageDraft> {
        let live: HashSet<&str> = self.live().map(|r| r.key.as_str()).collect();
        self.live()
            .map(|row| StageDraft {
                key: row.key.clone(),
                id: (!row.id.is_empty()).then(|| row.id.clone()),
                name: row.name.clone(),
                needs: row
                    .needs
                    .iter()
                    .filter(|need| live.contains(need.as_str()))
                    .cloned()
                    .collect(),
            })
            .collect()
    }

    /// The stages of the item that the draft leaves out: the ones that it removes.
    fn left_out<'a>(&self, todo: &'a Todo) -> Vec<&'a Stage> {
        let kept: HashSet<&str> = self
            .live()
            .filter(|r| !r.id.is_empty())
            .map(|r| r.id.as_str())
            .collect();
        todo.stages
            .iter()
            .filter(|s| !kept.contains(s.id.as_str()))
            .collect()
    }

    /// The stages that the draft leaves out and that hold a status or a note.
    fn going<'a>(&self, todo: &'a Todo) -> Vec<&'a Stage> {
        let mut gone = self.left_out(todo);
        gone.retain(|stage| has_history(stage));
        gone
    }

    /// The sentences of "What saving does".
    fn effects(&self, todo: &Todo) -> Vec<String> {
        let mut lines: Vec<String> = self
            .left_out(todo)
            .into_iter()
            .map(|stage| {
                if has_history(stage) {
                    format!(
                        "Removes {}, which {}; that is lost.",
                        called(stage),
                        holds(stage)
                    )
                } else {
                    format!("Removes {}.", called(stage))
                }
            })
            .collect();
        // A stored need on a stage that is not in the list cannot be drawn, so a save as drawn
        // does not write it.
        for row in self.live() {
            let Some(stage) = todo.stage(&row.id) else {
                continue;
            };
            let lost = stage
                .needs
                .iter()
                .filter(|need| todo.stage(need).is_none())
                .count();
            match lost {
                0 => {}
                1 => lines.push(format!(
                    "{} needs a stage that is no longer in the list; saving drops that need.",
                    called(stage)
                )),
                n => lines.push(format!(
                    "{} needs {n} stages that are no longer in the list; saving drops those needs.",
                    called(stage)
                )),
            }
        }
        let live: HashMap<&str, &Row> = self.live().map(|r| (r.key.as_str(), r)).collect();
        for row in self.live() {
            let Some(stage) = todo.stage(&row.id) else {
                continue;
            };
            if !matches!(stage.status, StageStatus::Done | StageStatus::InProgress) {
                continue;
            }
            for need in &row.needs {
                let Some(target) = live.get(need.as_str()) else {
                    continue;
                };
                if stage.needs.contains(&target.id) && !target.id.is_empty() {
                    continue;
                }
                let status = todo
                    .stage(&target.id)
                    .map_or(StageStatus::NotStarted, |s| s.status);
                if !status.is_finished() {
                    lines.push(format!(
                        "{} is {} and now needs {}, which is not finished.",
                        row.name.trim(),
                        layout::stage_words(stage.status).to_lowercase(),
                        target.name.trim()
                    ));
                }
            }
        }
        lines
    }
}

/// `todo.stages[3].needs` is the fourth stage of a write and its field `needs`.
fn stage_field(key: &str) -> Option<(usize, &str)> {
    let (place, field) = key.strip_prefix("todo.stages[")?.split_once("].")?;
    Some((place.parse().ok()?, field))
}

fn chip_label(row: &Row, number: usize) -> String {
    if row.named() {
        row.name.trim().to_owned()
    } else {
        format!("Stage {number}")
    }
}

fn status_of(todo: &Todo, row: &Row) -> StageStatus {
    todo.stage(&row.id)
        .map_or(StageStatus::NotStarted, |s| s.status)
}

fn placeholder(words: &str) -> Html {
    // The script redraws inside the region of this element.
    html! {
        svg data-dag width="0" height="0" aria-hidden="true" {}
        p.page-muted { (words) }
    }
}

/// The graph of a draft: the stages with a name, in the draft's order and with the draft's
/// needs and the status of each stage that the todo holds, and a line under it for each need
/// that closes a cycle.
fn picture(todo: &Todo, draft: &Draft) -> Html {
    let live: Vec<&Row> = draft.live().collect();
    if live.is_empty() {
        return placeholder("Name a stage to draw it here.");
    }
    let keys: HashSet<&str> = live.iter().map(|row| row.key.as_str()).collect();
    let stages: Vec<Stage> = live
        .iter()
        .map(|row| {
            let mut stage = Stage::new(row.name.trim());
            stage.id.clone_from(&row.key);
            stage.status = status_of(todo, row);
            stage.needs = row
                .needs
                .iter()
                .filter(|need| keys.contains(need.as_str()))
                .cloned()
                .collect();
            stage
        })
        .collect();
    let Some(layout) = graph::layout(&stages, false, 0) else {
        return placeholder("Too many stages to draw; the cards list them all.");
    };
    let captions: Vec<String> = stages
        .iter()
        .map(|s| format!("{} {}", glyph(s.status), shorten(&s.name, 24)))
        .collect();
    let nodes: Vec<DagNode<'_>> = live
        .iter()
        .zip(&captions)
        .zip(&stages)
        .enumerate()
        .map(|(i, ((row, caption), stage))| DagNode {
            key: Some(&row.key),
            status: Some(stage.status),
            ..DagNode::new(Node::Stage(i), caption)
        })
        .collect();
    html! {
        (dag::svg(&layout, &nodes, true))
        @for edge in layout.edges.iter().filter(|e| e.broken) {
            p.workflow-cycle role="status" { "Cycle: " (&stages[edge.to].name) " needs " (&stages[edge.from].name) }
        }
    }
}

/// What the preview answers and the page draws inside the graph's region: the graph, the list
/// "What saving does" and the boxes `drop` of the stages that would lose their history. `ticked`
/// are the boxes that the form had ticked.
fn fragment(todo: &Todo, draft: &Draft, ticked: &[String]) -> Html {
    let effects = draft.effects(todo);
    let going = draft.going(todo);
    html! {
        (picture(todo, draft))
        div.stage-effects {
            h3 { "What saving does" }
            ul data-effects {
                @for line in &effects { li { (line) } }
                @if effects.is_empty() { li.page-muted { "Nothing is removed and no finished stage waits for an unfinished one." } }
            }
            @for stage in &going {
                label.stage-drop {
                    input type="checkbox" name="drop" value=(&stage.id) required
                        checked[ticked.contains(&stage.id)];
                    span { "Drop " (called(stage)) ", which " (holds(stage)) }
                }
            }
        }
    }
}

struct Card<'a> {
    row: &'a Row,
    /// The card's place in the list, from 1; the blank card has none.
    number: Option<usize>,
    /// Every card of the draft: the card offers a chip for each but itself.
    rows: &'a [Row],
    todo: &'a Todo,
    /// The action of the form: a row button posts there with the key of its card.
    path: &'a str,
    /// Draw only the controls that the submitted form had (a form that was refused).
    rejected: bool,
    first: bool,
    last: bool,
    /// The only stage with a name: its "✕" is off, the todo keeps one.
    only: bool,
    /// Draw a chip for every other card. A form over the bound keeps the needs it holds as
    /// hidden fields instead, so that the page grows with the cards and not with their square.
    chips: bool,
}

fn stage_card(card: &Card<'_>) -> Html {
    let (row, has) = (card.row, card.row.has);
    let keep = |present: bool| !card.rejected || present;
    let id = card.number.map_or_else(
        || "stage-add".to_owned(),
        |number| format!("stage-{}", number - 1),
    );
    let title = card
        .number
        .map_or_else(|| "Add a stage".to_owned(), |n| format!("Stage {n}"));
    let number = card.number.map_or_else(String::new, |n| n.to_string());
    let target = format!(
        "{}?row={}",
        card.path,
        url::form_urlencoded::byte_serialize(row.key.as_bytes()).collect::<String>()
    );
    // The blank card is the one that the script copies into a stage, so its buttons stay in the
    // markup: they are off and unseen here, and the copy turns them on and names them.
    let blank = card.number.is_none();
    let which = if blank {
        "the new stage".to_owned()
    } else {
        format!("stage {number}")
    };
    let button = |action: &str, mark: &str, label: String, off: bool| {
        html! {
            button.btn.secondary name="action" value=(action) formaction=(&target) formnovalidate
                disabled[off || blank] aria-label=(label) { (mark) }
        }
    };
    let stored = card.todo.stage(&row.id);
    let nameless = stored.is_some() && !row.named();
    html! {
        li.stage-card.stage-added[row.elsewhere].stage-changed[row.now.is_some() || nameless] id=(id) {
            @if keep(has.id) { input type="hidden" name="stage_id" value=(&row.id); }
            @if keep(has.key) { input type="hidden" name="stage_key" value=(&row.key); }
            div.stage-head {
                div.stage-who {
                    strong.stage-title { (title) }
                    @if let Some(stage) = stored {
                        (layout::stage_badge(stage.status))
                        @if has_note(stage) { span.page-muted { "has a note" } }
                    }
                }
                // The blank card has no buttons until the script copies it into a stage.
                div.stage-buttons role="group" aria-label=(if blank { "New stage".to_owned() } else { format!("Stage {number}") }) hidden[blank] {
                    (button("up", "↑", format!("Move {which} up"), card.first))
                    (button("down", "↓", format!("Move {which} down"), card.last))
                    (button("remove", "✕", format!("Remove {which}"), card.only && row.named()))
                }
            }
            @if row.elsewhere {
                p.stage-elsewhere { strong { "Added elsewhere: " } "another change put this stage here after you opened the page." }
            }
            @if let Some(now) = &row.now {
                p.stage-now { strong { "In the item now: " } (now) }
            }
            @if nameless {
                p.stage-nameless { strong { "This stage has no name: " } "type one, or saving removes it" }
            }
            @if keep(has.name) {
                label.stage-name { "Name" input name="stage_name" value=(&row.name) autocomplete="off" aria-invalid=[(row.invalid == Some("name")).then_some("true")]; }
            }
            fieldset.stage-needs aria-invalid=[(row.invalid == Some("needs")).then_some("true")] {
                legend { "Needs" }
                @if !card.chips {
                    span.page-muted { "Not shown while the form holds more than " (GRAPH_MAX_NODES) " cards; the needs are kept" }
                    @for need in &row.needs {
                        input type="hidden" name="need" value={(&row.key) ":" (need)};
                    }
                } @else {
                    @if card.rows.iter().all(|other| other.key == row.key) {
                        span.page-muted { "No other stages yet" }
                    }
                    @for (i, other) in card.rows.iter().enumerate().filter(|(_, other)| other.key != row.key) {
                        label.stage-chip {
                            input type="checkbox" name="need" value={(&row.key) ":" (&other.key)}
                                checked[row.needs.contains(&other.key)];
                            span { (chip_label(other, i + 1)) }
                        }
                    }
                }
            }
        }
    }
}

/// What the page needs to be drawn once.
struct View<'a> {
    user: &'a SignedIn,
    item: &'a Item,
    todo: &'a Todo,
    /// The version that the form carries.
    hash: &'a str,
    /// The line about where the stages come from.
    origin: &'a str,
    form: &'a StageForm,
    draft: &'a Draft,
    /// The ids that the page says it drew.
    was: &'a [String],
    rejected: bool,
    unsaved: bool,
    /// The sentence that explains a refusal.
    sentence: Option<&'a str>,
}

fn editor(view: &View<'_>) -> Html {
    let View {
        user,
        item,
        todo,
        draft,
        ..
    } = *view;
    let path = format!("/items/{}/workflow", item.id);
    let back = format!("/items/{}", item.id);
    let all_rows = draft.rows.len();
    let named = draft.live().count();
    let full = draft.full();
    let chips = all_rows <= GRAPH_MAX_NODES;
    html! {
        p.stage-back { a.btn.secondary href=(&back) { "Back to item" } }
        p.page-muted data-origin { (view.origin) }
        @if let Some(sentence) = view.sentence { p.errors role="alert" { (sentence) } }
        form.card.workflow-editor.stage-edit data-draft data-unsaved[view.unsaved] method="post" action=(&path) {
            (layout::csrf_field(user)) (layout::version_field(view.hash, None))
            // Enter in a field saves; without this the first row button would answer it.
            button type="submit" hidden { "Save stages" }
            input type="hidden" name="needs_present" value="1";
            @for stage in view.was { input type="hidden" name="was" value=(stage); }
            div.workflow-columns {
                aside.workflow-graph aria-labelledby="graph-heading" {
                    div.workflow-graph-head {
                        h2 id="graph-heading" { "Graph" }
                        div.button-row {
                            button.btn.secondary type="button" name="remove_need" hidden { "✕ Remove the line" }
                            button.btn.secondary type="button" name="add_stage" hidden disabled[full] { "+ Add stage" }
                            noscript {
                                button.btn.secondary name="action" value="add" formaction=(&path) formnovalidate disabled[full] { "+ Add stage" }
                                button.btn.secondary name="action" value="draw" formaction=(&path) formnovalidate { "Draw again" }
                            }
                        }
                    }
                    p.page-muted.workflow-hint {
                        "The graph shows what each stage needs and where it stands. Tick the stages that a stage needs in its card. With a script you can also drag from the dot of a stage onto another stage to make it a prerequisite, drop on an empty place to add a stage, or click a line and press Delete to remove it."
                    }
                    (layout::toast(html! {}, None))
                    div.workflow-drawing.tracker-scroll { (fragment(todo, draft, &view.form.drop)) }
                }
                section.workflow-stages aria-labelledby="stages-heading" {
                    h2 id="stages-heading" { "Stages" }
                    @if full { p.page-muted.stage-limit { (full_sentence(named)) } }
                    ol.stage-list {
                        @for (i, row) in draft.rows.iter().enumerate() {
                            (stage_card(&Card {
                                row,
                                number: Some(i + 1),
                                rows: &draft.rows,
                                todo,
                                path: &path,
                                rejected: view.rejected,
                                first: i == 0,
                                last: i + 1 == all_rows,
                                only: named < 2,
                                chips,
                            }))
                        }
                        @if !full && (!view.rejected || draft.add_posted || draft.blank_named) {
                            (stage_card(&Card {
                                row: &draft.add,
                                number: None,
                                rows: &draft.rows,
                                todo,
                                path: &path,
                                rejected: view.rejected,
                                first: true,
                                last: true,
                                only: false,
                                chips,
                            }))
                        }
                    }
                }
            }
            (layout::button_row(vec![
                html! { button.btn type="submit" { "Save stages" } },
                html! { a.btn.secondary data-cancel href=(&back) { "Cancel" } },
            ]))
        }
    }
}

fn heading(item: &Item) -> String {
    let title = if item.title.is_empty() {
        "(untitled)"
    } else {
        &item.title
    };
    format!("Stages of {title}")
}

fn show(
    user: &SignedIn,
    dashboard: layout::Dashboard,
    status: StatusCode,
    view: &View<'_>,
) -> Response {
    page(
        true,
        Tab::Items,
        &heading(view.item),
        user,
        dashboard,
        status,
        editor(view),
    )
}

fn plain(
    user: &SignedIn,
    dashboard: layout::Dashboard,
    status: StatusCode,
    title: &str,
    sentence: &str,
    back: Option<ItemId>,
) -> Response {
    page(
        false,
        Tab::Items,
        title,
        user,
        dashboard,
        status,
        html! {
            p.errors role="alert" { (sentence) }
            @if let Some(back) = back { p { a.btn.secondary href={"/items/" (back)} { "Back to item" } } }
        },
    )
}

const NOT_A_TODO: &str = "only a todo has stages";

fn too_many(count: usize) -> String {
    format!(
        "this todo has {count} stages; the stage page edits at most {GRAPH_MAX_NODES}: use `noted todo stage` for the rest"
    )
}

/// Where the stages come from, as a sentence for `data-origin`.
fn origin(store: &noted_core::Store, todo: &Todo) -> Result<String, PageError> {
    Ok(match todo.workflow.as_deref() {
        Some(slug) => {
            let name = ops::list_workflows(store)?
                .into_iter()
                .find(|(known, _)| known == slug)
                .map_or_else(|| slug.to_owned(), |(_, w)| w.name);
            format!(
                "Started from workflow {name}. These stages belong to this todo; the workflow is not changed."
            )
        }
        None => "These stages belong to this todo.".to_owned(),
    })
}

/// What a handler found when it looked at the store.
struct Loaded {
    item: Item,
    hash: Hash,
    origin: String,
}

fn look(store: &noted_core::Store, id: ItemId) -> Result<Loaded, PageError> {
    let (item, hash) = load(store, id)?;
    let origin = match &item.todo {
        Some(todo) => origin(store, todo)?,
        None => String::new(),
    };
    Ok(Loaded { item, hash, origin })
}

/// `GET /items/{id}/workflow`: the stage page of a todo.
pub async fn form(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let dashboard = state.dashboard();
    let loaded = state.blocking(move |store, _| look(store, id)).await?;
    let Loaded { item, hash, origin } = loaded;
    let Some(todo) = &item.todo else {
        return Ok(plain(
            &user,
            dashboard,
            StatusCode::NOT_FOUND,
            "Stages",
            NOT_A_TODO,
            Some(id),
        ));
    };
    if todo.stages.len() > GRAPH_MAX_NODES {
        return Ok(plain(
            &user,
            dashboard,
            StatusCode::UNPROCESSABLE_ENTITY,
            &heading(&item),
            &too_many(todo.stages.len()),
            Some(id),
        ));
    }
    let form = StageForm::from_todo(todo, hash);
    let draft = form.draft(Some(todo));
    let hash = hash.to_string();
    Ok(show(
        &user,
        dashboard,
        StatusCode::OK,
        &View {
            user: &user,
            item: &item,
            todo,
            hash: &hash,
            origin: &origin,
            form: &form,
            draft: &draft,
            was: &form.was,
            rejected: false,
            unsaved: false,
            sentence: None,
        },
    ))
}

/// How a save ended.
enum Done {
    Saved,
    NotATodo,
    Refused {
        status: StatusCode,
        /// `None` for a stale save: the page words it.
        sentence: Option<String>,
        /// The problems of the op, which name stages by their place in the write; the page
        /// words them by card once it has the draft.
        problems: Vec<Problem>,
        loaded: Box<Loaded>,
    },
}

fn refuse(status: StatusCode, sentence: impl ToString, loaded: Loaded) -> Done {
    Done::Refused {
        status,
        sentence: Some(sentence.to_string()),
        problems: Vec::new(),
        loaded: Box::new(loaded),
    }
}

fn stale(loaded: Loaded) -> Done {
    Done::Refused {
        status: StatusCode::CONFLICT,
        sentence: None,
        problems: Vec::new(),
        loaded: Box::new(loaded),
    }
}

fn save_stages(
    store: &noted_core::Store,
    user: &SignedIn,
    id: ItemId,
    form: &StageForm,
) -> Result<Done, PageError> {
    let loaded = look(store, id)?;
    let Some(todo) = &loaded.item.todo else {
        return Ok(Done::NotATodo);
    };
    // A version that cannot be read is a version the author did not see: stale, so that the
    // redraw puts back and marks what the item has now.
    let Ok(posted) = form.hash.as_deref().unwrap_or_default().parse::<Hash>() else {
        return Ok(stale(loaded));
    };
    if posted != loaded.hash {
        return Ok(stale(loaded));
    }
    let draft = form.draft(Some(todo));
    if let Some(stage) = draft
        .going(todo)
        .into_iter()
        .find(|stage| !form.drop.contains(&stage.id))
    {
        let sentence = format!(
            "tick the box to drop {}, which {}",
            called(stage),
            holds(stage)
        );
        return Ok(refuse(StatusCode::UNPROCESSABLE_ENTITY, sentence, loaded));
    }
    match ops::replace_stages(
        store,
        &id,
        draft.drafts(),
        Expect::Hash(loaded.hash),
        &user.actor,
    ) {
        Ok(_) => Ok(Done::Saved),
        Err(OpError::Invalid(problems)) => {
            let sentence = OpError::Invalid(problems.clone()).to_string();
            Ok(Done::Refused {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                sentence: Some(sentence),
                problems,
                loaded: Box::new(loaded),
            })
        }
        Err(e) => match Issue::op(e)? {
            Issue(StatusCode::CONFLICT, _) => Ok(stale(look(store, id)?)),
            Issue(status, sentence) => Ok(refuse(status, sentence, loaded)),
        },
    }
}

/// `POST /items/{id}/workflow`: saves the stage list in one write, or, for a row button, draws
/// the page again with the action done to the draft.
pub async fn save(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    Query(query): Query<RowQuery>,
    CsrfForm(form): CsrfForm<StageForm>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let dashboard = state.dashboard();
    let Some(action) = Action::parse(form.action.as_deref()) else {
        return Err(PageError::BadRequest("unknown action".into()));
    };
    // More rows than a page of ours posts is not drawn again, whatever button sent it.
    if let Some(reason) = form.too_long() {
        return Ok(plain(
            &user,
            dashboard,
            StatusCode::UNPROCESSABLE_ENTITY,
            "Stages",
            &reason,
            Some(id),
        ));
    }
    if !matches!(action, Action::Save) {
        return again(&state, user, id, &form, &action, query.row.as_deref()).await;
    }
    // A form that names too many stages, or one that no page of ours drew, is drawn again with
    // every text in it and the reason, never replaced by a plain page.
    if form.too_big().is_some() || form.malformed().is_some() {
        return again(&state, user, id, &form, &Action::Draw, None).await;
    }
    let actor = user.clone();
    let posted = form.clone();
    let done = state
        .blocking(move |store, _| save_stages(store, &actor, id, &posted))
        .await?;
    match done {
        Done::Saved => Ok(redirect(id)),
        Done::NotATodo => Ok(plain(
            &user,
            dashboard,
            StatusCode::NOT_FOUND,
            "Stages",
            NOT_A_TODO,
            Some(id),
        )),
        Done::Refused {
            status,
            sentence,
            problems,
            loaded,
        } => {
            let Loaded { item, hash, origin } = *loaded;
            let Some(todo) = &item.todo else {
                return Err(PageError::NotFound);
            };
            let mut draft = form.draft(Some(todo));
            let mut was = form.was.clone();
            let mut sentence = sentence;
            if !problems.is_empty() {
                sentence = Some(draft.explain(&problems));
            }
            if status == StatusCode::CONFLICT {
                let gone = draft.leave_out(todo);
                was.retain(|stage| todo.stage(stage).is_some());
                was.extend(draft.put_back(todo, &was));
                let marked = draft.mark_differences(todo);
                let mut said = STALE.to_owned();
                if !gone.is_empty() {
                    said.push_str(". Removed in the meantime and left out: ");
                    said.push_str(&gone.join(", "));
                }
                match marked {
                    0 => {}
                    1 => said.push_str(
                        ". 1 card is marked \"In the item now\": it differs from the item as it is now, and saving again writes your draft over it",
                    ),
                    n => said.push_str(&format!(
                        ". {n} cards are marked \"In the item now\": they differ from the item as it is now, and saving again writes your draft over them"
                    )),
                }
                // Stages put back can take the draft over the bound: say so, and that removing
                // cards gets it under, so that the next save is not refused for the same reason.
                let named = draft.live().count();
                if named > GRAPH_MAX_NODES {
                    said.push_str(&format!(
                        ". The draft names {named} stages and the page saves at most {GRAPH_MAX_NODES}: remove {} before you save",
                        named - GRAPH_MAX_NODES
                    ));
                }
                sentence = Some(said);
            }
            let hash = hash.to_string();
            Ok(show(
                &user,
                dashboard,
                status,
                &View {
                    user: &user,
                    item: &item,
                    todo,
                    hash: &hash,
                    origin: &origin,
                    form: &form,
                    draft: &draft,
                    was: &was,
                    rejected: true,
                    unsaved: true,
                    sentence: sentence.as_deref(),
                },
            ))
        }
    }
}

/// A row button, the add button or the draw button: the page again, with the draft as it is
/// now. Nothing is written, and the version stays the one the author started from.
async fn again(
    state: &AppState,
    user: SignedIn,
    id: ItemId,
    form: &StageForm,
    action: &Action,
    row: Option<&str>,
) -> Result<Response, PageError> {
    let dashboard = state.dashboard();
    let Loaded { item, origin, .. } = state.blocking(move |store, _| look(store, id)).await?;
    let Some(todo) = &item.todo else {
        return Ok(plain(
            &user,
            dashboard,
            StatusCode::NOT_FOUND,
            "Stages",
            NOT_A_TODO,
            Some(id),
        ));
    };
    let mut draft = form.draft(Some(todo));
    let mut status = StatusCode::OK;
    let mut sentence = None;
    // A form that is not one of ours is drawn as it is, and no button acts on it.
    let malformed = form.malformed();
    let action = if malformed.is_some() {
        &Action::Draw
    } else {
        action
    };
    if let Some(said) = malformed {
        status = StatusCode::UNPROCESSABLE_ENTITY;
        sentence = Some(said);
    }
    match draft.apply(action, row) {
        Ok(()) => {}
        Err(Unfit::Bad(message)) => return Err(PageError::BadRequest(message.into())),
        Err(Unfit::Last) => {
            status = StatusCode::UNPROCESSABLE_ENTITY;
            sentence = Some(OpError::LastStage.to_string());
        }
        Err(Unfit::Full) => {
            status = StatusCode::UNPROCESSABLE_ENTITY;
            sentence = Some(full_sentence(draft.live().count()));
        }
    }
    if sentence.is_none()
        && let Some(big) = too_many_stages(draft.live().count())
    {
        status = StatusCode::UNPROCESSABLE_ENTITY;
        sentence = Some(big);
    }
    // The version stays as the form carried it, absent or unreadable included: the next save is
    // then refused as stale instead of taking a version that its author never saw.
    let version = form.hash.clone().unwrap_or_default();
    Ok(show(
        &user,
        dashboard,
        status,
        &View {
            user: &user,
            item: &item,
            todo,
            hash: &version,
            origin: &origin,
            form,
            draft: &draft,
            was: &form.was,
            rejected: false,
            unsaved: true,
            sentence: sentence.as_deref(),
        },
    ))
}

/// `POST /items/{id}/workflow/preview`: the graph and the effects of a draft; writes nothing.
pub async fn preview(
    State(state): State<AppState>,
    _user: SignedIn,
    Path(raw): Path<String>,
    CsrfForm(form): CsrfForm<StageForm>,
) -> Result<Response, PageError> {
    let id = id(&raw)?;
    let headers = [(header::CACHE_CONTROL, "no-store")];
    if let Some(reason) = form
        .too_long()
        .or_else(|| form.too_big())
        .or_else(|| form.malformed())
    {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            headers,
            html! { p.errors role="alert" { (reason) } },
        )
            .into_response());
    }
    let (item, _) = state.blocking(move |store, _| load(store, id)).await?;
    let Some(todo) = &item.todo else {
        return Err(PageError::NotFound);
    };
    let draft = form.draft(Some(todo));
    Ok((StatusCode::OK, headers, fragment(todo, &draft, &form.drop)).into_response())
}
