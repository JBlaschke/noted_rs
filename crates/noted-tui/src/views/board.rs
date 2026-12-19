//! The label board over the observed index.
use crate::{
    Effect, Msg, State, ViewId,
    app::{ItemDetail, Message, ObservedIndex, OpRequest, SizeClass},
    keymap::{self, Action},
    widgets::{
        panel::{NARROW, Panel},
        progress,
        prompt::{Answer, Prompt},
    },
};
use crate::{app::ConflictAction, worker::Job};
use noted_core::{
    Column, DocPath, Expect, Hash, ItemId, PosKey, StageStatus, TodoState, label::LabelDef,
    ops::CardSlot,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::Paragraph,
};
use std::{
    collections::VecDeque,
    sync::{Arc, OnceLock},
};

const VIEW: ViewId = ViewId::Board;
const SELECTED_ROWS_FROM: u16 = 34;
const SELECTED_ROWS: u16 = 8;
const WIDE_MIN: u16 = 26;
const WIDE_MAX: u16 = 40;
#[derive(Clone, Debug)]
enum Pending {
    Confirm(OpRequest),
    Color(String, LabelDef, Expect),
    Add(Vec<String>, usize, Expect),
    Labels(ItemId, Expect, Vec<String>),
    Move(OpRequest, Vec<Option<String>>, Origin),
    Relabel(Vec<String>, usize, Expect, Vec<String>),
    RelabelNew(Vec<String>, usize, Expect),
    RenameTo(String, Hash),
}
/// A submitted text prompt retains the observation it was editing on failure.
#[derive(Clone, Debug)]
pub(super) struct Draft<T> {
    pub(super) pending: T,
    pub(super) prompt: Prompt,
}

impl Pending {
    fn draft(&self, text: &str) -> Option<Draft<Self>> {
        let (tag, title) = match self {
            Self::Color(..) => ("color", "label colour"),
            Self::Add(..) => ("column", "column label"),
            Self::Labels(..) => ("labels", "labels"),
            Self::RelabelNew(..) => ("relabel_new", "new column label"),
            Self::RenameTo(..) => ("rename", "new label name"),
            _ => return None,
        };
        Some(Draft {
            pending: self.clone(),
            prompt: Prompt::line(VIEW, tag, title, text),
        })
    }
}

#[derive(Clone, Debug)]
struct Origin {
    column: Option<String>,
    rank: Option<PosKey>,
}

#[derive(Clone, Debug)]
enum Moving {
    Eligible(Origin),
    Superseded,
}

#[derive(Clone, Debug)]
struct Receipt {
    notice: Message,
    id: ItemId,
    hash: Hash,
    origin: Origin,
}

/// Board focus, fold choice and versioned prompt observations.
#[derive(Clone, Debug, Default)]
pub struct BoardState {
    columns: OnceLock<Arc<[Column]>>,
    column: Option<String>,
    selected: Option<ItemId>,
    unfolded: bool,
    pending: Option<Pending>,
    submitted: Vec<(OpRequest, Draft<Pending>)>,
    failed: VecDeque<Draft<Pending>>,
    moving: Option<Moving>,
    undo: Option<Receipt>,
    tick: Option<(ItemId, Hash)>,
    detail: Option<ItemDetail>,
    loading: Option<(ItemId, Hash)>,
}
impl BoardState {
    /// Invalidate the receipt at local mutation dispatch, including a move awaiting its reply.
    pub(crate) fn observe_effect(&mut self, effect: &Effect, message: &mut Option<Message>) {
        match effect {
            Effect::Op {
                owner: VIEW,
                request,
            } if matches!(request.as_ref(), OpRequest::MoveCard { .. }) => {
                self.take_undo(message);
            }
            Effect::Op { .. }
            | Effect::Edit(..)
            | Effect::Job(
                Job::Archive { .. }
                | Job::Sync
                | Job::Conflict {
                    action: ConflictAction::Restore | ConflictAction::Drop,
                    ..
                },
            ) => {
                self.take_undo(message);
                if self.moving.is_some() {
                    self.moving = Some(Moving::Superseded);
                }
            }
            _ => {}
        }
    }

    fn take_undo(&mut self, message: &mut Option<Message>) -> Option<Receipt> {
        let receipt = self.undo.take()?;
        if message.as_ref() == Some(&receipt.notice) {
            *message = None;
        }
        Some(receipt)
    }
}
fn columns(s: &State) -> Arc<[Column]> {
    s.board
        .columns
        .get_or_init(|| {
            let names = &s.shared.config.board.columns;
            if names.is_empty() {
                return Arc::from([]);
            }
            let mut board = s.shared.index.board(names);
            board
                .columns
                .retain(|c| c.label.is_some() || !c.open.is_empty() || !c.closed.is_empty());
            board.columns.into()
        })
        .clone()
}
fn position(s: &State, cols: &[Column]) -> usize {
    cols.iter()
        .position(|c| c.label == s.board.column)
        .unwrap_or(0)
}
fn settle_focus(s: &mut State) {
    let cols = columns(s);
    let Some(col) = cols.get(position(s, &cols)) else {
        s.board.column = None;
        s.board.selected = None;
        return;
    };
    s.board.column = col.label.clone();
    let mut visible = cards(col, s.board.unfolded);
    if !visible.any(|id| Some(*id) == s.board.selected) {
        s.board.selected = cards(col, s.board.unfolded).next().copied();
    }
}
/// Name of the column shown as focused in the frame.
pub(crate) fn focused_column(state: &State) -> Option<String> {
    let cols = columns(state);
    cols.get(position(state, &cols))
        .map(|c| name(&c.label).to_owned())
}
fn cards(c: &Column, unfolded: bool) -> impl Iterator<Item = &ItemId> {
    c.open.iter().chain(
        c.closed
            .iter()
            .take(if unfolded { c.closed.len() } else { 0 }),
    )
}
fn name(label: &Option<String>) -> &str {
    label.as_deref().unwrap_or("Unsorted")
}
fn op(request: OpRequest) -> Effect {
    Effect::Op {
        owner: VIEW,
        request: Box::new(request),
    }
}
fn move_card(
    s: &State,
    id: ItemId,
    expect: Expect,
    column: Option<String>,
    slot: CardSlot,
) -> OpRequest {
    OpRequest::MoveCard {
        observed: ObservedIndex(s.shared.index.clone()),
        seq: s.shared.seq,
        id,
        column,
        slot,
        expect,
        config: s.shared.config_hash,
    }
}
/// Whether the action has a target in the displayed halves.
pub fn offers(s: &State, a: Action) -> bool {
    use Action::*;
    let cols = columns(s);
    let i = position(s, &cols);
    if a == BoardInit {
        return true;
    }
    if a == UndoMove {
        return s.board.undo.is_some();
    }
    if s.board.moving.is_some()
        && matches!(a, Move | ReorderUp | ReorderDown | CardLeft | CardRight)
    {
        return false;
    }
    let Some(c) = cols.get(i) else { return false };
    let row = cards(c, s.board.unfolded)
        .position(|id| Some(*id) == s.board.selected)
        .unwrap_or(0);
    let n = cards(c, s.board.unfolded).count();
    match a {
        ToggleClosed => cols.iter().any(|c| !c.closed.is_empty()),
        PrevColumn => i > 0,
        NextColumn => i + 1 < cols.len(),
        Up | First => row > 0,
        Down | Last => row + 1 < n,
        CardLeft => n > 0 && i > 0,
        CardRight => n > 0 && i + 1 < cols.len(),
        ReorderUp => row > 0 && row < c.open.len(),
        ReorderDown => row + 1 < c.open.len(),
        ColumnLeft => i > 0 && cols[i - 1].label.is_some(),
        ColumnRight => c.label.is_some() && i + 1 < cols.len(),
        AddColumn | RemoveColumn | LabelColor | ColumnLabel | Rename => c.label.is_some(),
        Open | Edit | ExternalEdit | CopyLink | CancelReopen | EditTags | Move => n > 0,
        Tick => c.open.get(row).is_some_and(|id| {
            s.board.tick.is_none()
                && s.shared
                    .index
                    .get(id)
                    .and_then(|e| e.todo.as_ref())
                    .is_some_and(|t| t.current_stage.is_some() && t.waits_for.is_empty())
        }),
        _ => false,
    }
}
/// Handles board navigation, prompt answers and versioned operation receipts.
pub fn handle(s: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    if let Msg::ItemLoaded(reply) = msg {
        detail_loaded(s, reply);
    }
    let mut effects = handle_message(s, msg);
    if s.view == VIEW
        && s.prompt.is_none()
        && let Some(draft) = s.board.failed.pop_front()
    {
        s.board.pending = Some(draft.pending);
        s.prompt = Some(draft.prompt);
    }
    if let Some(load) = ensure_detail(s) {
        effects.get_or_insert_default().push(load);
    }
    effects
}

/// Whether the `Selected` panel is drawn: a wide frame of at least 34 rows (§9 "Board").
fn selected_shown(s: &State) -> bool {
    s.shared.class() != SizeClass::Compact && s.shared.size.1 >= SELECTED_ROWS_FROM
}

/// The card that the `Selected` panel and the keys speak of.
fn focused_card(s: &State) -> Option<ItemId> {
    let cols = columns(s);
    let c = cols.get(position(s, &cols))?;
    cards(c, s.board.unfolded)
        .find(|id| Some(**id) == s.board.selected)
        .or_else(|| cards(c, s.board.unfolded).next())
        .copied()
}

/// Asks for the item behind the `Selected` panel when the one held is not the version drawn.
fn ensure_detail(s: &mut State) -> Option<Effect> {
    if s.view != VIEW || !selected_shown(s) {
        return None;
    }
    let id = focused_card(s)?;
    let hash = s.shared.index.get(&id)?.hash;
    if s.board
        .detail
        .as_ref()
        .is_some_and(|d| d.item.id == id && d.hash == hash)
    {
        return None;
    }
    s.board.detail = None;
    if s.board.loading == Some((id, hash)) {
        return None;
    }
    s.board.loading = Some((id, hash));
    Some(Effect::LoadItem(id))
}

fn detail_loaded(s: &mut State, reply: &crate::app::ItemLoaded) {
    if s.board.loading.is_some_and(|(id, _)| id == reply.id) {
        s.board.loading = None;
        s.board.detail = reply
            .result
            .as_ref()
            .ok()
            .filter(|d| {
                s.shared
                    .index
                    .get(&reply.id)
                    .is_some_and(|e| e.hash == d.hash)
            })
            .cloned();
    }
}

fn handle_message(s: &mut State, msg: &Msg) -> Option<Vec<Effect>> {
    match msg {
        Msg::Reloaded(_) => {
            s.board.columns.take();
            settle_focus(s);
            None
        }
        Msg::Go(VIEW) | Msg::Back if s.view == VIEW => {
            settle_focus(s);
            None
        }
        Msg::Key(key) => act(s, keymap::action(VIEW, *key)?),
        Msg::PromptDone { owner, answer, .. } if *owner == VIEW => {
            let pending = s.board.pending.take()?;
            let draft = match answer {
                Answer::Text(text) => pending.draft(text),
                _ => None,
            };
            let req = match (pending, answer) {
                (Pending::Confirm(req), Answer::Yes) => req,
                (Pending::Move(mut req, choices, origin), Answer::Choice(i)) => {
                    if let OpRequest::MoveCard { column, .. } = &mut req {
                        *column = choices.get(*i)?.clone();
                        s.board.moving = Some(Moving::Eligible(origin));
                    }
                    req
                }
                (Pending::Relabel(mut columns, i, expect, choices), Answer::Choice(n)) => {
                    match choices.get(*n) {
                        Some(label) => {
                            columns[i].clone_from(label);
                            OpRequest::SetColumns { columns, expect }
                        }
                        None => {
                            s.board.pending = Some(Pending::RelabelNew(columns, i, expect));
                            s.prompt =
                                Some(Prompt::line(VIEW, "relabel_new", "new column label", ""));
                            return Some(vec![]);
                        }
                    }
                }
                (Pending::RelabelNew(mut columns, i, expect), Answer::Text(text)) => {
                    columns[i] = text.trim().into();
                    OpRequest::SetColumns { columns, expect }
                }
                (Pending::RenameTo(from, config), Answer::Text(text)) => {
                    let to = text.trim().to_owned();
                    if to.is_empty() || to == from {
                        s.shared.message = Some(Message::info("the name is unchanged"));
                        return Some(vec![]);
                    }
                    let count = s.shared.index.labelled(&from).len();
                    let items = if count == 1 { "item" } else { "items" };
                    s.prompt = Some(Prompt::confirm(
                        VIEW,
                        "rename_label",
                        &format!("Rename {from} to {to} on {count} {items}?"),
                    ));
                    s.board.pending = Some(Pending::Confirm(OpRequest::RenameLabel {
                        from,
                        to,
                        config,
                    }));
                    return Some(vec![]);
                }
                (Pending::Add(mut columns, i, expect), Answer::Text(text)) => {
                    columns.insert(i, text.trim().into());
                    OpRequest::SetColumns { columns, expect }
                }
                (Pending::Color(name, mut def, expect), Answer::Text(text)) => {
                    def.color = if text.trim().is_empty() {
                        None
                    } else {
                        match text.trim().parse() {
                            Ok(color) => Some(color),
                            Err(e) => {
                                s.shared.message = Some(Message::error(format!("{e}")));
                                if let Some(draft) = draft {
                                    s.board.pending = Some(draft.pending);
                                    s.prompt = Some(draft.prompt);
                                }
                                return Some(vec![]);
                            }
                        }
                    };
                    OpRequest::DefineLabel { name, def, expect }
                }
                (Pending::Labels(id, expect, old), Answer::Text(text)) => {
                    let new: Vec<String> = text.split_whitespace().map(String::from).collect();
                    OpRequest::SetLabels {
                        id,
                        expect,
                        add: new.iter().filter(|x| !old.contains(x)).cloned().collect(),
                        remove: old.into_iter().filter(|x| !new.contains(x)).collect(),
                    }
                }
                _ => return None,
            };
            if let Some(draft) = draft {
                s.board.submitted.push((req.clone(), draft));
            }
            Some(vec![op(req)])
        }
        Msg::ItemLoaded(reply) if s.board.tick.is_some_and(|(id, _)| id == reply.id) => {
            let (id, hash) = s.board.tick.take()?;
            match &reply.result {
                Ok(detail) if detail.hash == hash => {
                    let stage = detail.item.todo.as_ref()?.next_stage()?;
                    Some(vec![op(OpRequest::SetStage {
                        id,
                        expect: Expect::Hash(hash),
                        stage: stage.id.clone(),
                        status: StageStatus::Done,
                    })])
                }
                _ => {
                    s.shared.message = Some(Message::error("card changed; refreshing"));
                    Some(vec![Effect::Reload])
                }
            }
        }
        Msg::OpDone(done) => {
            if done.owner == VIEW
                && let Some(i) = s
                    .board
                    .submitted
                    .iter()
                    .position(|(req, _)| req == &done.request)
            {
                let (_, draft) = s.board.submitted.remove(i);
                if done.result.is_err() {
                    s.board.failed.push_back(draft);
                }
            }
            if let OpRequest::MoveCard {
                id, column, slot, ..
            } = &done.request
                && done.owner == VIEW
            {
                let origin = if matches!(slot, CardSlot::Rank(_)) {
                    None
                } else {
                    s.board.moving.take()
                };
                if let Ok(ok) = &done.result {
                    s.board.column = column.clone();
                    s.board.selected = Some(*id);
                    if matches!(slot, CardSlot::Rank(_)) {
                        s.shared.message = Some(Message::info("move undone"));
                    }
                    if let Some(Moving::Eligible(origin)) = origin
                        && let Some(hash) = ok
                            .changes
                            .iter()
                            .find(|change| change.path == DocPath::item(id))
                            .and_then(|change| change.hash)
                    {
                        let notice = Message::info(format!(
                            "moved to {}{}U undo",
                            name(column),
                            s.shared.theme.separator()
                        ));
                        s.shared.message = Some(notice.clone());
                        s.board.undo = Some(Receipt {
                            id: *id,
                            hash,
                            origin,
                            notice,
                        });
                    }
                }
            }
            None
        }
        _ => None,
    }
}
fn act(s: &mut State, a: Action) -> Option<Vec<Effect>> {
    use Action::*;
    let config = s.shared.config_hash;
    let expect = Expect::Hash(config);
    if a == BoardInit {
        s.board.pending = Some(Pending::Confirm(OpRequest::BoardInit { config }));
        s.prompt = Some(Prompt::confirm(VIEW, "init", "set up board?"));
        return Some(vec![]);
    }
    if a == UndoMove {
        let receipt = s.board.take_undo(&mut s.shared.message)?;
        return Some(vec![op(move_card(
            s,
            receipt.id,
            Expect::Hash(receipt.hash),
            receipt.origin.column,
            CardSlot::Rank(receipt.origin.rank),
        ))]);
    }
    let cols = columns(s);
    let i = position(s, &cols);
    let c = cols.get(i)?;
    let ids: Vec<_> = cards(c, s.board.unfolded).copied().collect();
    let row = ids
        .iter()
        .position(|id| Some(*id) == s.board.selected)
        .unwrap_or(0);
    if c.label.is_none()
        && matches!(
            a,
            AddColumn | RemoveColumn | LabelColor | ColumnLeft | ColumnRight | ColumnLabel | Rename
        )
    {
        s.shared.message = Some(Message::info("Unsorted is not a column"));
        return Some(vec![]);
    }
    if !offers(s, a) {
        return None;
    }
    match a {
        ToggleClosed => {
            if s.board.unfolded && row >= c.open.len() {
                s.board.selected = c.open.last().copied()
            }
            s.board.unfolded = !s.board.unfolded;
            settle_focus(s)
        }
        PrevColumn | NextColumn => {
            let j = if a == PrevColumn { i - 1 } else { i + 1 };
            s.board.column = cols[j].label.clone();
            s.board.selected = cards(&cols[j], s.board.unfolded).next().copied();
        }
        Up | Down | First | Last => {
            s.board.selected = Some(
                ids[match a {
                    Up => row - 1,
                    Down => row + 1,
                    First => 0,
                    _ => ids.len() - 1,
                }],
            )
        }
        ColumnLeft | ColumnRight | AddColumn | RemoveColumn | LabelColor | ColumnLabel | Rename => {
            let label = c.label.clone()?;
            let mut names = s.shared.config.board.columns.clone();
            let pos = names.iter().position(|x| x == &label)?;
            match a {
                ColumnLeft | ColumnRight => {
                    names.swap(pos, if a == ColumnLeft { pos - 1 } else { pos + 1 });
                    return Some(vec![op(OpRequest::SetColumns {
                        columns: names,
                        expect,
                    })]);
                }
                ColumnLabel => {
                    let mut choices: Vec<String> = s
                        .shared
                        .config
                        .labels
                        .keys()
                        .cloned()
                        .chain(s.shared.index.labels().into_iter().map(|l| l.name))
                        .filter(|l| !names.contains(l))
                        .collect();
                    choices.sort();
                    choices.dedup();
                    let mut options = choices.clone();
                    options.push(if s.shared.theme.ascii {
                        "a new label...".into()
                    } else {
                        "a new label…".into()
                    });
                    s.prompt = Some(Prompt::choice(
                        VIEW,
                        "relabel",
                        &format!("column {label} is the label"),
                        options,
                        0,
                    ));
                    s.board.pending = Some(Pending::Relabel(names, pos, expect, choices));
                }
                Rename => {
                    s.prompt = Some(Prompt::line(
                        VIEW,
                        "rename",
                        &format!("new name for the label {label}"),
                        &label,
                    ));
                    s.board.pending = Some(Pending::RenameTo(label, config));
                }
                AddColumn => {
                    s.board.pending = Some(Pending::Add(names, pos + 1, expect));
                    s.prompt = Some(Prompt::line(VIEW, "column", "column label", ""))
                }
                RemoveColumn => {
                    names.remove(pos);
                    s.board.pending = Some(Pending::Confirm(OpRequest::SetColumns {
                        columns: names,
                        expect,
                    }));
                    s.prompt = Some(Prompt::confirm(VIEW, "remove", "remove column?"))
                }
                _ => {
                    let def = s
                        .shared
                        .config
                        .labels
                        .get(&label)
                        .cloned()
                        .unwrap_or_default();
                    s.prompt = Some(Prompt::line(
                        VIEW,
                        "color",
                        "label colour",
                        &def.color.map(|v| v.to_string()).unwrap_or_default(),
                    ));
                    s.board.pending = Some(Pending::Color(label, def, expect))
                }
            }
        }
        _ => {
            let id = *ids.get(row)?;
            let e = s.shared.index.get(&id)?;
            let expect = Expect::Hash(e.hash);
            s.board.selected = Some(id);
            let origin = || Origin {
                column: c.label.clone(),
                rank: e.todo.as_ref().and_then(|t| t.rank.clone()),
            };
            let effect = match a {
                CardLeft | CardRight | ReorderUp | ReorderDown => {
                    let (col, slot) = match a {
                        CardLeft => (i - 1, CardSlot::Top),
                        CardRight => (i + 1, CardSlot::Top),
                        ReorderUp => (i, CardSlot::Before(ids[row - 1])),
                        _ => (i, CardSlot::After(ids[row + 1])),
                    };
                    s.board.moving = Some(Moving::Eligible(origin()));
                    op(move_card(s, id, expect, cols[col].label.clone(), slot))
                }
                Move => {
                    let choices: Vec<_> = std::iter::once(None)
                        .chain(s.shared.config.board.columns.iter().cloned().map(Some))
                        .collect();
                    s.prompt = Some(Prompt::choice(
                        VIEW,
                        "move",
                        "move to",
                        choices.iter().map(|x| name(x).into()).collect(),
                        choices.iter().position(|x| x == &c.label).unwrap_or(0),
                    ));
                    s.board.pending = Some(Pending::Move(
                        move_card(s, id, expect, None, CardSlot::Top),
                        choices,
                        origin(),
                    ));
                    return Some(vec![]);
                }
                Open => Effect::Msg(Box::new(Msg::OpenItem(id))),
                Edit => Effect::Msg(Box::new(Msg::OpenEditor(id, e.hash))),
                ExternalEdit => Effect::Edit(id, e.hash),
                CopyLink => Effect::Copy(format!("noted:{id}")),
                CancelReopen => {
                    let cancelled = e.todo.as_ref()?.state != TodoState::Cancelled;
                    s.board.pending = Some(Pending::Confirm(OpRequest::SetCancelled {
                        id,
                        expect,
                        cancelled,
                    }));
                    s.prompt = Some(Prompt::confirm(
                        VIEW,
                        "cancel",
                        if cancelled {
                            "cancel todo?"
                        } else {
                            "reopen todo?"
                        },
                    ));
                    return Some(vec![]);
                }
                EditTags => {
                    s.board.pending = Some(Pending::Labels(id, expect, e.tags.clone()));
                    s.prompt = Some(Prompt::line(VIEW, "labels", "labels", &e.tags.join(" ")));
                    return Some(vec![]);
                }
                Tick => {
                    s.board.tick = Some((id, e.hash));
                    Effect::LoadItem(id)
                }
                _ => return None,
            };
            return Some(vec![effect]);
        }
    }
    Some(vec![])
}
/// Draws visible columns and scrolls the selected card into its panel.
pub fn draw(s: &State, f: &mut Frame, area: Rect) {
    let theme = &s.shared.theme;
    let cols = columns(s);
    if cols.is_empty() {
        let inner = Panel::new("Board", None, true).draw(theme, f, area);
        theme.empty(
            f,
            inner,
            &format!(
                "No board columns yet{}I sets up todo, doing, blocked and done",
                theme.separator()
            ),
        );
        return;
    }
    let i = position(s, &cols);
    let wide = s.shared.class() != SizeClass::Compact;
    let selected_rows = if selected_shown(s) {
        SELECTED_ROWS.min(area.height / 2)
    } else {
        0
    };
    let [area, below] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(selected_rows)]).areas(area);
    let width = if wide {
        (area.width.saturating_sub(2) / u16::try_from(cols.len()).unwrap_or(u16::MAX).max(1))
            .clamp(WIDE_MIN, WIDE_MAX)
    } else {
        0
    };
    let count = if wide {
        usize::from(area.width / width)
    } else if area.width < NARROW {
        1
    } else {
        usize::from(area.width / 26)
    }
    .clamp(1, cols.len());
    let start = (i + 1).saturating_sub(count);
    let [panels, footer] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(u16::from(count < cols.len())),
    ])
    .areas(area);
    let rects = if wide {
        Layout::horizontal(vec![Constraint::Length(width); count]).split(panels)
    } else {
        Layout::horizontal(vec![Constraint::Fill(1); count]).split(panels)
    };
    let mut hidden = vec![];
    for (j, c) in cols.iter().enumerate() {
        if !(start..start + count).contains(&j) {
            let summary = format!("{} {}", name(&c.label), c.open.len());
            let space = if area.width < NARROW { "" } else { " " };
            hidden.push(if j < start {
                let arrow = if theme.ascii { "<" } else { "‹" };
                format!("{arrow}{space}{summary}")
            } else {
                let arrow = if theme.ascii { ">" } else { "›" };
                format!("{summary}{space}{arrow}")
            });
            continue;
        }
        let mut panel = Panel::new(
            name(&c.label),
            Some(c.open.len().to_string()),
            j == i && s.prompt.is_none(),
        );
        panel.title_style =
            Some(theme.label(c.label.as_ref().and_then(|l| s.shared.config.labels.get(l))));
        let inner = panel.draw(theme, f, rects[j - start]);
        let selected = cards(c, s.board.unfolded)
            .find(|id| Some(**id) == s.board.selected)
            .or_else(|| cards(c, s.board.unfolded).next());
        let mut lines = vec![];
        let mut at = 0;
        for closed in [false, true] {
            let ids = if closed {
                if c.closed.is_empty() {
                    continue;
                }
                let mark = match (s.board.unfolded, theme.ascii) {
                    (true, true) => "v",
                    (false, true) => ">",
                    (true, false) => "▾",
                    (false, false) => "▸",
                };
                lines.push(Line::styled(
                    format!("{mark} Closed ({})", c.closed.len()),
                    theme.dim(),
                ));
                if !s.board.unfolded {
                    continue;
                }
                &c.closed
            } else {
                &c.open
            };
            for id in ids {
                let Some(e) = s.shared.index.get(id) else {
                    continue;
                };
                let active = j == i && Some(id) == selected;
                if wide {
                    let card = wide_card(s, c, e, closed, active, inner.width);
                    lines.extend(card);
                    if active {
                        at = lines.len() - 1;
                    }
                    continue;
                }
                if active {
                    at = lines.len()
                }
                let glyph = theme.glyph(e);
                let progress = format!(" {}/{}", e.progress.done, e.progress.total);
                let width =
                    usize::from(inner.width).saturating_sub(3 + glyph.width() + progress.len());
                let title = theme.truncate(&e.title, width);
                lines.push(theme.row(
                    active,
                    Line::from(vec![
                        glyph,
                        Span::raw(" "),
                        Span::styled(
                            title,
                            if closed {
                                theme.dim()
                            } else {
                                Default::default()
                            },
                        ),
                        Span::styled(progress, theme.dim()),
                    ]),
                ));
                let mut meta: Vec<_> = e
                    .tags
                    .iter()
                    .filter(|l| Some(*l) != c.label.as_ref())
                    .cloned()
                    .collect();
                if let Some(d) = e.todo.as_ref().and_then(|t| t.due) {
                    meta.push(d.to_string())
                }
                if !meta.is_empty() {
                    lines.push(theme.detail(Span::styled(meta.join(" "), theme.dim())))
                }
            }
        }
        let offset = (at + 1).saturating_sub(inner.height.into());
        f.render_widget(
            Paragraph::new(
                lines
                    .into_iter()
                    .skip(offset)
                    .take(inner.height.into())
                    .collect::<Vec<_>>(),
            ),
            inner,
        )
    }
    f.render_widget(Paragraph::new(hidden.join(" ")).style(theme.dim()), footer);
    if selected_rows > 0 {
        draw_selected(s, f, below);
    }
}

/// A card of the wide Board: the title on up to two lines, then the dim facts (§9 "Board").
fn wide_card(
    s: &State,
    column: &Column,
    e: &noted_core::Entry,
    closed: bool,
    active: bool,
    width: u16,
) -> Vec<Line<'static>> {
    let theme = &s.shared.theme;
    let glyph = theme.glyph(e);
    let indent = 2 + glyph.width() + 1;
    let room = usize::from(width).saturating_sub(indent).max(1);
    let text = |line: &Line<'_>| -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>()
            .trim_end()
            .to_owned()
    };
    let wrapped = crate::theme::wrap(
        &Line::from(e.title.clone()),
        u16::try_from(room).unwrap_or(u16::MAX),
    );
    let mut titles = vec![text(&wrapped[0])];
    if wrapped.len() > 1 {
        let rest = wrapped[1..].iter().map(text).collect::<Vec<_>>().join(" ");
        titles.push(theme.truncate(&rest, room));
    }
    let title_style = if closed {
        theme.dim()
    } else {
        Default::default()
    };
    let mut lines = vec![];
    for (n, title) in titles.into_iter().enumerate() {
        if n == 0 {
            lines.push(theme.row(
                active,
                Line::from(vec![
                    glyph.clone(),
                    Span::raw(" "),
                    Span::styled(title, title_style),
                ]),
            ));
        } else {
            let mut line = Line::from(vec![
                Span::raw(" ".repeat(indent)),
                Span::styled(title, title_style),
            ]);
            if active {
                line = line.patch_style(theme.selected());
            }
            lines.push(line);
        }
    }
    let mut facts: Vec<String> = e
        .tags
        .iter()
        .filter(|l| Some(*l) != column.label.as_ref())
        .map(|l| format!("#{l}"))
        .collect();
    if !e.progress.is_empty() {
        facts.push(format!(
            "{} {}",
            progress::bar(e.progress, progress::CELLS, theme),
            progress::label(e.progress)
        ));
    }
    if let Some(due) = e.todo.as_ref().and_then(|t| t.due) {
        facts.push(due.to_string());
    }
    if !facts.is_empty() {
        lines.push(Line::from(vec![
            Span::raw(" ".repeat(indent)),
            Span::styled(theme.truncate(&facts.join("  "), room), theme.dim()),
        ]));
    }
    lines
}

/// The panel under the columns: what the focused card is. It takes no key.
fn draw_selected(s: &State, f: &mut Frame, area: Rect) {
    let theme = &s.shared.theme;
    let inner = Panel::new("Selected", None, false).draw(theme, f, area);
    let entry = focused_card(s).and_then(|id| s.shared.index.get(&id));
    let Some(e) = entry else {
        theme.empty(f, inner, "No card selected");
        return;
    };
    let width = usize::from(inner.width);
    let mut lines = vec![Line::styled(
        theme.truncate(&e.title, width),
        theme.selected(),
    )];
    let mut facts = Line::default();
    if let Some(state) = noted_core::work_state(e) {
        facts.push_span(theme.todo(state));
        facts.push_span(format!(" {}", super::item::work_label(state)));
    }
    let mut more = vec![];
    if let Some(todo) = &e.todo {
        if let Some(workflow) = &todo.workflow {
            more.push(workflow.clone());
        }
        if let Some(due) = todo.due {
            more.push(format!("due {due}"));
        }
    }
    for part in more {
        facts.push_span(theme.separator());
        facts.push_span(part);
    }
    lines.push(facts);
    let mut labels = Line::default();
    for tag in &e.tags {
        if !labels.spans.is_empty() {
            labels.push_span(" ");
        }
        labels.push_span(Span::styled(
            format!("#{tag}"),
            theme.label(s.shared.config.labels.get(tag)),
        ));
    }
    if labels.spans.is_empty() {
        labels = Line::styled("no labels", theme.dim());
    }
    lines.push(labels);
    let detail = s
        .board
        .detail
        .as_ref()
        .filter(|d| d.item.id == e.id && d.hash == e.hash);
    let mut stages = Line::from(Span::styled(
        format!("Stages {}  ", progress::label(e.progress)),
        theme.dim(),
    ));
    match detail.and_then(|d| d.item.todo.as_ref()) {
        Some(todo) if !todo.stages.is_empty() => {
            for stage in todo.stages.iter().take(4) {
                stages.push_span(Span::styled(
                    format!("{} {}  ", theme.stage(stage.status), stage.name),
                    theme.status(stage.status),
                ));
            }
            if todo.stages.len() > 4 {
                stages.push_span(Span::styled(
                    format!("+{} more", todo.stages.len() - 4),
                    theme.dim(),
                ));
            }
        }
        Some(_) => stages.push_span(Span::styled("none", theme.dim())),
        None => {
            if let Some(next) = e.todo.as_ref().and_then(|t| t.current_stage.as_ref()) {
                stages.push_span(Span::raw(next.clone()));
            }
        }
    }
    lines.push(stages);
    f.render_widget(
        Paragraph::new(
            lines
                .into_iter()
                .take(inner.height.into())
                .collect::<Vec<_>>(),
        ),
        inner,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_jobs_that_mutate_the_store_invalidate_a_move() {
        let id = "01M8RQKSEG0000000000000002".parse().unwrap();
        let hash = Hash::of(b"item");
        let origin = Origin {
            column: Some("doing".into()),
            rank: None,
        };
        let notice = Message::info("moved to blocked · U undo");
        let conflict = |action| Job::Conflict {
            id: "conflict".into(),
            action,
        };
        for (job, writes) in [
            (Job::Status, false),
            (conflict(ConflictAction::Show), false),
            (Job::OpenBlob { request: 1, hash }, false),
            (Job::SaveBlob(hash, "copy".into()), false),
            (conflict(ConflictAction::Restore), true),
            (conflict(ConflictAction::Drop), true),
            (Job::Sync, true),
            (
                Job::Archive {
                    id,
                    resource: "sample".into(),
                    expect: Expect::Hash(hash),
                },
                true,
            ),
        ] {
            let mut board = BoardState {
                undo: Some(Receipt {
                    id,
                    hash,
                    origin: origin.clone(),
                    notice: notice.clone(),
                }),
                ..Default::default()
            };
            let effect = Effect::Job(job);
            let mut message = Some(notice.clone());
            board.observe_effect(&effect, &mut message);
            assert_eq!(board.undo.is_none(), writes);
            assert_eq!(message.is_none(), writes);
            board.moving = Some(Moving::Eligible(origin.clone()));
            board.observe_effect(&effect, &mut None);
            assert_eq!(matches!(board.moving, Some(Moving::Superseded)), writes);
        }
    }
}
