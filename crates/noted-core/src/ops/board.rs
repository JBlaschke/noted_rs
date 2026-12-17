use super::*;
use crate::config::StoreConfig;
use crate::index::{TodoFilter, TodoSort, TodoView, WorkState, work_state};
use crate::label::{DEFAULT_COLUMNS, default_labels};
use crate::limits::{MAX_BOARD_COLUMNS, MAX_PLAN_ATTEMPTS};

fn checked_config(store: &Store, expect: Expect) -> Result<(StoreConfig, Vec<u8>, Hash), OpError> {
    let path = DocPath::config();
    let (bytes, hash) = checked_doc(store, &path, expect)?
        .ok_or_else(|| StoreError::NotAStore(store.dir().into()))?;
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
    write_doc(DocPath::config(), Some(hash), cfg.to_bytes())
}

fn stale(store: &Store, path: DocPath) -> Result<OpError, StoreError> {
    Ok(StoreError::Stale {
        current: store.live_hash(&path)?,
        path,
    }
    .into())
}

fn retry_plan<T>(
    store: &Store,
    path: DocPath,
    shown_head: Option<u64>,
    mut plan: impl FnMut(u64, bool) -> Result<Option<T>, OpError>,
) -> Result<T, OpError> {
    for attempt in 0..MAX_PLAN_ATTEMPTS {
        let head = match (attempt, shown_head) {
            (0, Some(seq)) => seq,
            _ => store.plan_head()?,
        };
        if let Some(value) = plan(head, attempt == 0)? {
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
    let cards: Vec<_> = target.open.iter().copied().filter(|i| *i != id).collect();
    let rank = |id: &ItemId| index.get(id)?.todo.as_ref()?.rank.as_ref();
    let ranked = cards.partition_point(|id| rank(id).is_some());
    let split = match slot {
        CardSlot::Top => 0,
        CardSlot::End => ranked,
        CardSlot::Before(a) | CardSlot::After(a) => {
            let i = cards.iter().position(|id| id == a)?;
            (i + usize::from(matches!(slot, CardSlot::After(_)))).min(ranked)
        }
        CardSlot::Rank(_) => unreachable!("exact ranks have no neighbours"),
    };
    let endpoint = |i: usize| {
        let id = cards.get(i)?;
        Some((rank(id)?.clone(), *id))
    };
    Some(PositionWindow {
        left: split.checked_sub(1).and_then(endpoint),
        right: endpoint(split),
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
        .cloned()
        // The midpoint avoids trailing zeroes; a finite interval can contain only
        // such keys. Allow enough bytes for the immediate successor of the lower key.
        .or_else(|| window.least_key(item.id, 1 + lo.map_or(0, |k| k.as_str().len())))
        .ok_or_else(|| OpError::NoRank {
            before: left.map(|s| s.1),
            after: right.map(|s| s.1),
        })?;
    let key_len = rank.as_str().len();
    todo(item)?.rank = Some(rank);
    item.normalize();
    let size = item.to_bytes().len();
    if size > MAX_DOC_BYTES as usize {
        let budget = (MAX_DOC_BYTES as usize).saturating_sub(size - key_len);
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
    let intent = MoveIntent {
        id: *id,
        column,
        slot,
        expect,
        config: *config,
    };
    retry_plan(store, DocPath::item(id), Some(seq), |head, first| {
        intent.attempt(store, first.then_some(index), head, actor)
    })
}

struct MoveIntent<'a> {
    id: ItemId,
    column: Option<&'a str>,
    slot: CardSlot,
    expect: Expect,
    config: Hash,
}

// An unreadable index row has no hash. Observe just that path; if it is readable
// now, its column and neighbours must come from a new plan.
fn ineligible_anchor(
    store: &Store,
    index: &Index,
    id: ItemId,
) -> Result<Option<BatchDoc>, OpError> {
    let path = DocPath::item(&id);
    let expected = if let Some(e) = index.get(&id) {
        Some(e.hash)
    } else if index.unreadable().iter().any(|row| row.path == path) {
        let live = store.live_hash(&path)?;
        match checked_doc(store, &path, live.map_or(Expect::Absent, Expect::Hash)) {
            Ok(Some((bytes, _))) if Item::parse(&bytes).is_ok_and(|item| item.id == id) => {
                return Ok(None);
            }
            Err(e) if e.is_stale() => return Ok(None),
            Ok(_) | Err(OpError::Store(StoreError::TooLarge { .. })) => live,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    Ok(Some(BatchDoc {
        path,
        expected,
        action: BatchAction::Check,
    }))
}

impl MoveIntent<'_> {
    fn attempt(
        &self,
        store: &Store,
        shown: Option<&Index>,
        head: u64,
        actor: &str,
    ) -> Result<Option<Change>, OpError> {
        let (cfg, marker, _) = checked_config(store, Expect::Hash(self.config))?;
        let (old, hash) = checked_item(store, &self.id, self.expect)?;
        let mut item = old.clone();
        let open = todo(&mut item)?.derived_state() == TodoState::Open;
        let columns = &cfg.board.columns;
        if let Some(column) = self.column
            && !columns.iter().any(|c| c == column)
        {
            return Err(OpError::NotAColumn(column.into()));
        }
        item.tags.retain(|tag| !columns.contains(tag));
        item.tags.extend(self.column.map(str::to_owned));
        item.updated = change_time();
        let mut checks = vec![dependency(DocPath::config(), self.config)];
        let mut refusal = None;
        if open {
            if let CardSlot::Rank(rank) = &self.slot {
                todo(&mut item)?.rank = rank.clone();
            } else {
                let anchor = match self.slot {
                    CardSlot::Before(a) | CardSlot::After(a) => Some(a),
                    _ => None,
                };
                if anchor == Some(self.id) {
                    return Err(invalid("rank", "cannot place a card beside itself"));
                }
                let fresh;
                let index = if let Some(index) = shown {
                    index
                } else {
                    fresh = Index::build(store)?;
                    &fresh
                };
                if let Some(window) = card_window(index, columns, self.column, self.id, &self.slot)
                {
                    let ids: BTreeSet<_> = anchor
                        .into_iter()
                        .chain(window.left.as_ref().map(|s| s.1))
                        .chain(window.right.as_ref().map(|s| s.1))
                        .collect();
                    checks.extend(
                        ids.into_iter()
                            .filter_map(|id| index.get(&id))
                            .map(|e| dependency(DocPath::item(&e.id), e.hash)),
                    );
                    refusal = assign_rank(&mut item, &window).err();
                } else {
                    let id = anchor.ok_or_else(|| invalid("column", "missing target column"))?;
                    let Some(check) = ineligible_anchor(store, index, id)? else {
                        return Ok(None);
                    };
                    refusal = Some(
                        StoreError::Stale {
                            path: check.path.clone(),
                            current: check.expected,
                        }
                        .into(),
                    );
                    checks.push(check);
                }
            }
        }
        let docs = if refusal.is_some() {
            // The same observed versions fence both answers; a negative batch writes nothing.
            checks.insert(1, dependency(DocPath::item(&self.id), hash));
            checks
        } else {
            let mut docs = prepare(store, &mut item, Some((&old, hash)), vec![], actor, None)?;
            docs.splice(1..1, checks);
            docs
        };
        match commit(store, Some(head), docs, Some(&marker), actor) {
            Ok(Some(changes)) => {
                if let Some(error) = refusal {
                    return Err(error);
                }
                Ok(Some(
                    changes
                        .into_iter()
                        .next()
                        .ok_or(OpError::NotFound(self.id))?,
                ))
            }
            Err(OpError::Store(StoreError::Stale { path, .. }))
                if path != DocPath::config() && path != DocPath::item(&self.id) =>
            {
                Ok(None)
            }
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        }
    }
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
#[derive(Default)]
struct InitScan {
    index: Index,
    unplaced: BTreeMap<ItemId, Item>,
    tails: BTreeMap<String, PosKey>,
    versions: BTreeMap<DocPath, Hash>,
}

impl InitScan {
    fn collect(store: &Store, columns: &[String]) -> Result<Self, StoreError> {
        let mut observed = Vec::new();
        store.visit_items(|path, doc| {
            observed.push((path, doc));
            Ok(())
        })?;

        let mut scan = Self::default();
        for (path, doc) in observed {
            let (bytes, hash) = match doc {
                Ok(doc) => doc,
                Err(StoreError::TooLarge { .. }) => continue,
                Err(e) => return Err(e),
            };
            let file_id = path.item_id();
            scan.versions.insert(path, hash);
            let Ok(item) = Item::parse(&bytes) else {
                continue;
            };
            if file_id != Some(item.id) {
                continue;
            }
            if item.kind == Kind::Todo
                && let Some(todo) = &item.todo
            {
                if let Some(column) = columns.iter().find(|c| item.tags.contains(c)) {
                    if let Some(rank) = &todo.rank
                        && scan.tails.get(column).is_none_or(|tail| tail < rank)
                    {
                        scan.tails.insert(column.clone(), rank.clone());
                    }
                } else if todo.derived_state() != TodoState::Cancelled {
                    scan.unplaced.insert(item.id, item.clone());
                }
            }
            scan.index.insert(item, hash);
        }
        scan.index = scan.index.finish();
        Ok(scan)
    }
}

fn plan_init(
    store: &Store,
    mut cfg: StoreConfig,
    config: Hash,
    actor: &str,
) -> Result<Vec<BatchDoc>, OpError> {
    let mut docs = vec![initial_columns(&mut cfg, config)?];
    let columns = &cfg.board.columns;
    let mut scan = InitScan::collect(store, columns)?;
    let order = scan.index.todos(&TodoFilter {
        view: TodoView::All,
        sort: TodoSort::Tree,
        ..TodoFilter::default()
    });
    let mut read = store.doc_reader(true);
    for id in order {
        let Some(old) = scan.unplaced.remove(&id) else {
            continue;
        };
        let entry = scan.index.get(&id).ok_or(OpError::NotFound(id))?;
        let column = match work_state(entry) {
            Some(WorkState::NotStarted) => "todo",
            Some(WorkState::InProgress) => "doing",
            Some(WorkState::Blocked) => "blocked",
            Some(WorkState::Done) => "done",
            _ => continue,
        };
        if !columns.iter().any(|c| c == column) {
            continue;
        }
        let mut item = old.clone();
        item.updated = change_time();
        item.tags.push(column.into());
        let window = PositionWindow {
            // Init appends a new rank. Using this card's id for the lower bound
            // rules out reusing the tail key even when looking for a shorter key.
            left: scan.tails.get(column).cloned().map(|rank| (rank, id)),
            right: None,
        };
        assign_rank(&mut item, &window)?;
        if let Some(rank) = &todo(&mut item)?.rank {
            scan.tails.insert(column.into(), rank.clone());
        }
        scan.versions.remove(&DocPath::item(&id)); // the item write carries this check
        docs.extend(prepare_with_reader(
            &mut read,
            &mut item,
            Some((&old, entry.hash)),
            vec![],
            actor,
            None,
        )?);
    }
    docs.extend(scan.versions.into_iter().map(|(p, h)| dependency(p, h)));
    Ok(docs)
}

/// Initializes the board and places eligible cards.
pub fn board_init(store: &Store, config: &Hash, actor: &str) -> Result<Vec<Change>, OpError> {
    retry_plan(store, DocPath::config(), None, |head, _| {
        let (cfg, marker, _) = checked_config(store, Expect::Hash(*config))?;
        let docs = plan_init(store, cfg, *config, actor)?;
        match commit(store, Some(head), docs, Some(&marker), actor) {
            Err(OpError::Store(StoreError::Stale { path, .. })) if path != DocPath::config() => {
                Ok(None)
            }
            result => result,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(store: &Store, title: &str) -> ItemId {
        create_item(
            store,
            &Index::build(store).unwrap(),
            NewItem {
                kind: Kind::Todo,
                title: title.into(),
                ..NewItem::default()
            },
            "setup",
        )
        .unwrap()
        .0
    }

    #[test]
    fn exhausted_plans_count_head_movement_on_commits_and_negative_answers() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let mut pair = [card(&store, "first"), card(&store, "second")];
        pair.sort();
        let [anchor, id] = pair;
        set_columns(&store, &["todo".into()], Expect::Any, "setup").unwrap();
        let config = load_config(&store).unwrap().1;
        move_card(
            &store,
            &Index::build(&store).unwrap(),
            store.plan_head().unwrap(),
            &anchor,
            Some("todo"),
            CardSlot::Rank(Some("0".parse().unwrap())),
            Expect::Any,
            &config,
            "setup",
        )
        .unwrap();
        let noise = DocPath::workflow("unrelated").unwrap();
        for slot in [
            CardSlot::End,
            CardSlot::Top,
            CardSlot::Before(ItemId::generate()),
        ] {
            let before = store.preview_snapshot().unwrap();
            let shown = Index::build(&store).unwrap();
            let path = DocPath::item(&id);
            let hash = before.docs[&path];
            let intent = MoveIntent {
                id,
                column: Some("todo"),
                slot,
                expect: Expect::Hash(hash),
                config,
            };
            let mut attempts = 0;
            let err = retry_plan(&store, path.clone(), Some(before.head), |head, first| {
                attempts += 1;
                let bytes = format!("name='revision {head}'\n[[stages]]\nname='step'\n");
                store
                    .write(&noise, bytes.as_bytes(), Expect::Any, "other")
                    .unwrap();
                intent.attempt(&store, first.then_some(&shown), head, "move")
            })
            .unwrap_err();
            assert!(
                matches!(err, OpError::Store(StoreError::Stale { path: p,current:Some(h) }) if p==path && h==hash)
            );
            assert_eq!(attempts, MAX_PLAN_ATTEMPTS);
            let mut after = store.preview_snapshot().unwrap();
            let mut expected = before.docs;
            expected.remove(&noise);
            after.docs.remove(&noise);
            assert_eq!(after.docs, expected);
            assert_eq!(after.head - before.head, attempts as u64);
        }
    }

    #[test]
    fn a_closed_move_does_not_check_even_an_obsolete_unranked_anchor() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let open = card(&store, "open");
        let closed = card(&store, "closed");
        let anchor = card(&store, "anchor");
        let (mut item, hash) = load_item(&store, &closed).unwrap();
        item.todo.as_mut().unwrap().state = TodoState::Cancelled;
        store
            .write(
                &DocPath::item(&closed),
                &item.to_bytes(),
                Expect::Hash(hash),
                "setup",
            )
            .unwrap();
        set_columns(&store, &["todo".into()], Expect::Any, "setup").unwrap();
        let config = load_config(&store).unwrap().1;
        move_card(
            &store,
            &Index::build(&store).unwrap(),
            store.plan_head().unwrap(),
            &anchor,
            Some("todo"),
            CardSlot::Rank(None),
            Expect::Any,
            &config,
            "setup",
        )
        .unwrap();
        let shown = Index::build(&store).unwrap();
        let head = store.plan_head().unwrap();
        std::fs::remove_file(store.dir().join(DocPath::item(&anchor).as_str())).unwrap();
        let before = store.preview_snapshot().unwrap();
        let attempt = |id| {
            MoveIntent {
                id,
                column: Some("todo"),
                slot: CardSlot::Before(anchor),
                expect: Expect::Hash(shown.get(&id).unwrap().hash),
                config,
            }
            .attempt(&store, Some(&shown), head, "move")
            .unwrap()
        };
        // No head movement: only the old anchor Check can invalidate this first plan.
        assert!(attempt(open).is_none());
        assert_eq!(store.preview_snapshot().unwrap(), before);
        assert_eq!(attempt(closed).unwrap().path, DocPath::item(&closed));
        let page = store
            .changes_since(head, crate::limits::MAX_CHANGE_PAGE)
            .unwrap();
        assert_eq!(
            page.changes.into_iter().map(|c| c.path).collect::<Vec<_>>(),
            [DocPath::item(&closed), DocPath::events(&closed)]
        );
    }

    #[test]
    fn changed_tree_parent_invalidates_init_even_without_journal_movement() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let (parent, _) = create_item(
            &store,
            &Index::default(),
            NewItem {
                title: "parent".into(),
                ..NewItem::default()
            },
            "setup",
        )
        .unwrap();
        create_item(
            &store,
            &Index::build(&store).unwrap(),
            NewItem {
                kind: Kind::Todo,
                place: Placement::Last(Some(parent)),
                title: "child".into(),
                ..NewItem::default()
            },
            "setup",
        )
        .unwrap();
        let head = store.plan_head().unwrap();
        let (cfg, marker, hash) = checked_config(&store, Expect::Any).unwrap();
        let docs = plan_init(&store, cfg, hash, "board").unwrap();
        let path = DocPath::item(&parent);
        let (mut note, _) = load_item(&store, &parent).unwrap();
        note.position = "00".parse().unwrap();
        let bytes = note.to_bytes();
        std::fs::write(store.dir().join(path.as_str()), &bytes).unwrap();
        let before = store.preview_snapshot().unwrap();
        assert_eq!(before.head, head);
        assert!(
            matches!(commit(&store,Some(head),docs,Some(&marker),"board"), Err(OpError::Store(StoreError::Stale{path:p,current:Some(h)})) if p==path && h==Hash::of(&bytes))
        );
        assert_eq!(store.preview_snapshot().unwrap(), before);
    }

    #[test]
    fn repair_of_an_unprojected_parent_replans_lost_child_order() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let (parent, _) = create_item(
            &store,
            &Index::default(),
            NewItem {
                title: "parent".into(),
                ..Default::default()
            },
            "setup",
        )
        .unwrap();
        let (child, _) = create_item(
            &store,
            &Index::build(&store).unwrap(),
            NewItem {
                kind: Kind::Todo,
                title: "child".into(),
                place: Placement::Last(Some(parent)),
                ..Default::default()
            },
            "setup",
        )
        .unwrap();
        let other = card(&store, "other root");
        let path = DocPath::item(&parent);
        let file = store.dir().join(path.as_str());
        let (valid, parent_hash) = store.read(&path).unwrap().unwrap();
        let (cfg, marker, hash) = checked_config(&store, Expect::Any).unwrap();
        let head = store.plan_head().unwrap();
        for bad in [
            b"broken".to_vec(),
            load_item(&store, &other).unwrap().0.to_bytes(),
        ] {
            std::fs::write(&file, bad).unwrap();
            let docs = plan_init(&store, cfg.clone(), hash, "board").unwrap();
            let order: Vec<_> = docs
                .iter()
                .filter(|d| matches!(d.action, BatchAction::Write(_)))
                .filter_map(|d| d.path.item_id().filter(|id| d.path == DocPath::item(id)))
                .collect();
            assert_eq!(order, [other, child]);
            std::fs::write(&file, &valid).unwrap();
            let before = store.preview_snapshot().unwrap();
            assert_eq!(before.head, head);
            assert!(
                matches!(commit(&store,Some(head),docs,Some(&marker),"board"),Err(OpError::Store(StoreError::Stale{path:p,current:Some(h)})) if p==path && h==parent_hash)
            );
            assert_eq!(store.preview_snapshot().unwrap(), before);
        }
        let changes = board_init(&store, &hash, "board").unwrap();
        assert_eq!(
            changes.into_iter().map(|c| c.path).collect::<Vec<_>>(),
            [
                DocPath::config(),
                DocPath::item(&child),
                DocPath::events(&child),
                DocPath::item(&other),
                DocPath::events(&other)
            ]
        );
        let rank = |id| {
            load_item(&store, &id)
                .unwrap()
                .0
                .todo
                .unwrap()
                .rank
                .unwrap()
        };
        assert!(rank(child) < rank(other));
    }

    #[test]
    fn board_init_checks_the_shown_marker_and_carrier_before_refusing_promotion() {
        for repair_marker in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::init(dir.path(), "test").unwrap();
            let id = card(&store, "unplaced");
            let (mut cfg, _) = load_config(&store).unwrap();
            cfg.board.columns.push("todo".into());
            cfg.labels = (0..=crate::limits::MAX_LABELS)
                .map(|i| (format!("label{i}"), Default::default()))
                .collect();
            let marker = DocPath::config();
            let item_path = DocPath::item(&id);
            let (mut item, _) = load_item(&store, &id).unwrap();
            item.todo.as_mut().unwrap().stages[0]
                .needs
                .push("absent".into());
            std::fs::write(dir.path().join(marker.as_str()), cfg.to_bytes()).unwrap();
            std::fs::write(dir.path().join(item_path.as_str()), item.to_bytes()).unwrap();
            store.reconcile().unwrap();
            let (_, shown) = load_config(&store).unwrap();
            let mut expected = store.preview_snapshot().unwrap();

            let (path, bytes) = if repair_marker {
                cfg.labels.clear();
                (marker.clone(), cfg.to_bytes())
            } else {
                item.tags.push("todo".into());
                item.todo.as_mut().unwrap().stages[0].needs.clear();
                (item_path, item.to_bytes())
            };
            let repaired = Hash::of(&bytes);
            expected.docs.insert(path.clone(), repaired);
            let file = dir.path().join(path.as_str());
            super::super::tests::interleave(move || std::fs::write(file, bytes).unwrap());
            let result = board_init(&store, &shown, "board");
            if repair_marker {
                assert!(
                    matches!(result, Err(OpError::Store(StoreError::Stale { path, current: Some(hash) })) if path == marker && hash == repaired)
                );
            } else {
                // The fresh scan finds the card already placed; the marker stays a Check.
                assert!(result.unwrap().is_empty());
            }
            assert_eq!(store.preview_snapshot().unwrap(), expected);
        }
    }

    #[test]
    fn bulk_plan_rejects_changed_carrier_or_log_and_recollects_new_cards() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "test").unwrap();
        let id = card(&store, "first");
        let (cfg, marker, hash) = checked_config(&store, Expect::Any).unwrap();
        for path in [DocPath::item(&id), DocPath::events(&id)] {
            let head = store.plan_head().unwrap();
            let docs = plan_init(&store, cfg.clone(), hash, "board").unwrap();
            let (mut bytes, old) = store.read(&path).unwrap().unwrap();
            bytes.extend(b"\n");
            store
                .write(&path, &bytes, Expect::Hash(old), "other")
                .unwrap();
            let before = store.preview_snapshot().unwrap();
            assert!(
                matches!(commit(&store,Some(head),docs,Some(&marker),"board"), Err(OpError::Store(StoreError::Stale {path:p,..})) if p==path)
            );
            assert_eq!(store.preview_snapshot().unwrap(), before);
        }
        let head = store.plan_head().unwrap();
        let docs = plan_init(&store, cfg, hash, "board").unwrap();
        let later = card(&store, "second");
        let before = store.preview_snapshot().unwrap();
        assert!(
            commit(&store, Some(head), docs, Some(&marker), "board")
                .unwrap()
                .is_none()
        );
        assert_eq!(store.preview_snapshot().unwrap(), before);
        let actual = board_init(&store, &hash, "board")
            .unwrap()
            .into_iter()
            .map(|c| c.path)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            actual,
            BTreeSet::from([
                DocPath::config(),
                DocPath::item(&id),
                DocPath::events(&id),
                DocPath::item(&later),
                DocPath::events(&later)
            ])
        );
    }
}
