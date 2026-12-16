use super::*;
use crate::config::StoreConfig;
use crate::index::{TodoFilter, TodoSort, TodoView, WorkState, work_state};
use crate::label::{DEFAULT_COLUMNS, default_labels};
use crate::limits::{MAX_BOARD_COLUMNS, MAX_LABELS, MAX_PLAN_ATTEMPTS};

fn checked_config(store: &Store, expect: Expect) -> Result<(StoreConfig, Vec<u8>, Hash), OpError> {
    let path = DocPath::config();
    let doc = store.read(&path)?;
    check(&path, doc.as_ref().map(|d| d.1), expect)?;
    let (bytes, hash) = doc.ok_or_else(|| StoreError::NotAStore(store.dir().into()))?;
    Ok((crate::store::parse_config(&bytes)?, bytes, hash))
}

fn initial_columns(cfg: &mut StoreConfig, hash: Hash) -> Result<BatchDoc, OpError> {
    if !cfg.board.columns.is_empty() {
        return Ok(dependency(DocPath::config(), hash));
    }
    cfg.board.columns = DEFAULT_COLUMNS.map(String::from).to_vec();
    for (name, definition) in default_labels() {
        cfg.labels.entry(name).or_insert(definition);
    }
    if cfg.labels.len() > MAX_LABELS {
        return Err(invalid("labels", "too many label definitions"));
    }
    write_doc(DocPath::config(), Some(hash), cfg.to_bytes())
}

fn stale(store: &Store, path: DocPath) -> Result<OpError, StoreError> {
    Ok(StoreError::Stale {
        current: store.read(&path)?.map(|d| d.1),
        path,
    }
    .into())
}

fn retry_plan<T>(
    store: &Store,
    path: DocPath,
    mut plan: impl FnMut(usize) -> Result<Option<T>, OpError>,
) -> Result<T, OpError> {
    for attempt in 0..MAX_PLAN_ATTEMPTS {
        if let Some(value) = plan(attempt)? {
            return Ok(value);
        }
    }
    Err(stale(store, path)?)
}

fn card_window(
    index: &Index,
    columns: &[String],
    column: Option<&str>,
    id: ItemId,
    slot: &CardSlot,
) -> Option<PositionWindow> {
    let board = index.board(columns);
    let target = board
        .columns
        .iter()
        .find(|c| c.label.as_deref() == column)?;
    let ranked: Vec<_> = target
        .open
        .iter()
        .copied()
        .filter(|i| *i != id)
        .map_while(|i| {
            index
                .get(&i)?
                .todo
                .as_ref()?
                .rank
                .clone()
                .map(|rank| (rank, i))
        })
        .collect();
    let split = match slot {
        CardSlot::Top => 0,
        CardSlot::End => ranked.len(),
        CardSlot::Before(a) | CardSlot::After(a) => {
            if !target.open.contains(a) {
                return None;
            }
            ranked
                .iter()
                .position(|s| s.1 == *a)
                .map_or(ranked.len(), |i| {
                    i + usize::from(matches!(slot, CardSlot::After(_)))
                })
        }
        CardSlot::Rank(_) => unreachable!("exact ranks have no neighbours"),
    };
    Some(PositionWindow {
        left: split.checked_sub(1).map(|i| ranked[i].clone()),
        right: ranked.get(split).cloned(),
    })
}

fn assign_rank(item: &mut Item, window: &PositionWindow) -> Result<(), OpError> {
    let left = window.left.as_ref();
    let right = window.right.as_ref();
    let lo = left.map(|s| &s.0);
    let hi = right.map(|s| &s.0);
    let middle = PosKey::between(lo, hi);
    let rank = [Some(&middle), lo, hi]
        .into_iter()
        .flatten()
        .find(|k| {
            let candidate = (*k, item.id);
            left.is_none_or(|(k, i)| (k, *i) < candidate)
                && right.is_none_or(|(k, i)| candidate < (k, *i))
        })
        .ok_or_else(|| OpError::NoRank {
            before: left.map(|s| s.1),
            after: right.map(|s| s.1),
        })?;
    todo(item)?.rank = Some(rank.clone());
    item.normalize();
    let size = item.to_bytes().len();
    if size > MAX_DOC_BYTES as usize {
        let budget = (MAX_DOC_BYTES as usize).saturating_sub(size - rank.as_str().len());
        let shorter = window
            .least_key(item.id, budget)
            .ok_or_else(|| invalid("rank", "no fitting rank within the item size limit"))?;
        todo(item)?.rank = Some(shorter);
    }
    Ok(())
}

// The contract carries every version and placement input explicitly.
/// Moves a card against the versions observed on the board.
#[allow(clippy::too_many_arguments)]
pub fn move_card(
    store: &Store,
    index: &Index,
    seq: u64,
    id: &ItemId,
    column: Option<&str>,
    slot: CardSlot,
    expect: Expect,
    config: &Hash,
    actor: &str,
) -> Result<Change, OpError> {
    retry_plan(store, DocPath::item(id), |attempt| {
        let head = if attempt == 0 {
            seq
        } else {
            store.plan_head()?
        };
        let (cfg, marker, _) = checked_config(store, Expect::Hash(*config))?;
        let (old, hash) = checked_item(store, id, expect)?;
        let mut item = old.clone();
        let open = todo(&mut item)?.derived_state() == TodoState::Open;
        let columns = &cfg.board.columns;
        if let Some(column) = column
            && !columns.iter().any(|c| c == column)
        {
            return Err(OpError::NotAColumn(column.into()));
        }
        item.tags.retain(|tag| !columns.contains(tag));
        item.tags.extend(column.map(str::to_owned));
        item.updated = change_time();
        let mut checks = vec![dependency(DocPath::config(), *config)];
        if open {
            if let CardSlot::Rank(rank) = &slot {
                todo(&mut item)?.rank = rank.clone();
            } else {
                let anchor = match slot {
                    CardSlot::Before(a) | CardSlot::After(a) => Some(a),
                    _ => None,
                };
                if anchor == Some(*id) {
                    return Err(invalid("rank", "cannot place a card beside itself"));
                }
                let fresh;
                let index = if attempt == 0 {
                    index
                } else {
                    fresh = Index::build(store)?;
                    &fresh
                };
                let Some(window) = card_window(index, columns, column, *id, &slot) else {
                    let path = DocPath::item(
                        &anchor.ok_or_else(|| invalid("column", "missing target column"))?,
                    );
                    let error = stale(store, path)?;
                    if store.plan_head()? != head {
                        return Ok(None);
                    }
                    return Err(error);
                };
                if let Err(error) = assign_rank(&mut item, &window) {
                    if store.plan_head()? != head {
                        return Ok(None);
                    }
                    return Err(error);
                }
                let ids: BTreeSet<_> = anchor
                    .into_iter()
                    .chain(window.left.map(|s| s.1))
                    .chain(window.right.map(|s| s.1))
                    .collect();
                checks.extend(
                    ids.into_iter()
                        .filter_map(|i| index.get(&i))
                        .map(|e| dependency(DocPath::item(&e.id), e.hash)),
                );
            }
        }
        let mut docs = prepare(store, &mut item, Some((&old, hash)), vec![], actor, None)?;
        docs.splice(1..1, checks);
        match commit(store, Some(head), docs, Some(&marker), actor) {
            Ok(Some(changes)) => Ok(Some(
                changes.into_iter().next().ok_or(OpError::NotFound(*id))?,
            )),
            Err(StoreError::Stale { path, .. })
                if path != DocPath::config() && path != DocPath::item(id) =>
            {
                Ok(None)
            }
            Ok(None) => Ok(None),
            Err(e) => Err(e.into()),
        }
    })
}
/// Replaces the configured board columns.
pub fn set_columns(
    store: &Store,
    columns: &[String],
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    let (mut config, _, hash) = checked_config(store, expect)?;
    let mut seen = BTreeSet::new();
    if columns.len() > MAX_BOARD_COLUMNS
        || columns
            .iter()
            .any(|c| !crate::item::is_tag(c) || !seen.insert(c))
    {
        return Err(invalid(
            "board.columns",
            "expected a bounded list of distinct label names",
        ));
    }
    config.board.columns = columns.to_vec();
    let doc = write_doc(DocPath::config(), Some(hash), config.to_bytes())?;
    apply(store, vec![doc], actor)?
        .pop()
        .ok_or_else(|| invalid("board.columns", "missing configuration change"))
}
/// Initializes the board and places eligible cards.
pub fn board_init(store: &Store, config: &Hash, actor: &str) -> Result<Vec<Change>, OpError> {
    retry_plan(store, DocPath::config(), |_| {
        let head = store.plan_head()?;
        let (mut cfg, marker, _) = checked_config(store, Expect::Hash(*config))?;
        let mut docs = vec![initial_columns(&mut cfg, *config)?];
        // Index::build visits every item under one scan lock. Use that fresh scan for
        // tree order and work state, then load each carrier at exactly its scanned hash.
        let scan = Index::build(store)?;
        let columns = &cfg.board.columns;
        let mut tails = BTreeMap::new();
        for e in scan.entries() {
            if let Some(rank) = e.todo.as_ref().and_then(|t| t.rank.as_ref())
                && let Some(column) = columns.iter().find(|c| e.tags.contains(c))
            {
                let tail = tails
                    .entry(column.as_str())
                    .or_insert_with(|| (rank.clone(), e.id));
                if (&tail.0, tail.1) < (rank, e.id) {
                    *tail = (rank.clone(), e.id);
                }
            }
        }
        let order = scan.todos(&TodoFilter {
            view: TodoView::Open,
            sort: TodoSort::Tree,
            ..TodoFilter::default()
        });
        for id in order {
            let Some(e) = scan.get(&id) else { continue };
            if columns.iter().any(|c| e.tags.contains(c)) {
                continue;
            }
            let column = match work_state(e) {
                Some(WorkState::NotStarted) => "todo",
                Some(WorkState::InProgress) => "doing",
                Some(WorkState::Blocked) => "blocked",
                _ => continue,
            };
            if !columns.iter().any(|c| c == column) {
                continue;
            }
            let (old, hash) = match checked_item(store, &id, Expect::Hash(e.hash)) {
                Err(error) if error.is_stale() => return Ok(None),
                result => result?,
            };
            let mut item = old.clone();
            item.updated = change_time();
            item.tags.push(column.into());
            let window = PositionWindow {
                left: tails.get(column).cloned(),
                right: None,
            };
            assign_rank(&mut item, &window)?;
            if let Some(rank) = &todo(&mut item)?.rank {
                tails.insert(column, (rank.clone(), id));
            }
            docs.extend(prepare(
                store,
                &mut item,
                Some((&old, hash)),
                vec![],
                actor,
                None,
            )?);
        }
        match commit(store, Some(head), docs, Some(&marker), actor) {
            Err(StoreError::Stale { path, .. }) if path != DocPath::config() => Ok(None),
            result => Ok(result?),
        }
    })
}
