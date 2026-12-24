use super::*;
use crate::limits::MAX_STAGE_NEEDS;

/// One stage of the list that `replace_stages` writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageDraft {
    /// Names this stage in the `needs` of the others; not empty, unique in the list.
    pub key: String,
    /// `Some`: the id of a stage the item has, which keeps its status, note and time;
    /// `None`: a new stage.
    pub id: Option<String>,
    /// The name, trimmed when it is written.
    pub name: String,
    /// The `key`s of the drafts this stage needs.
    pub needs: Vec<String>,
}

/// Replaces the whole stage list of a todo in one write that checks `expect` (D47). The result
/// goes through the shared write path, so `check_stages` and the stage lock apply as for
/// `edit_stages`. `Ok(None)`: the list is the stored one and nothing is written.
pub fn replace_stages(
    store: &Store,
    id: &ItemId,
    drafts: Vec<StageDraft>,
    expect: Expect,
    actor: &str,
) -> Result<Option<Change>, OpError> {
    let (mut probe, _) = checked_item(store, id, expect)?;
    let at = probe.updated;
    if !apply_drafts(&mut probe, &drafts, at)? {
        return Ok(None);
    }
    change(store, id, expect, actor, |item| {
        let at = item.updated;
        apply_drafts(item, &drafts, at)?;
        Ok(None)
    })
    .map(Some)
}

// Replaces the stages of the todo by the drafts and reports whether the list differs afterwards.
// An unchanged list leaves the item as it is.
fn apply_drafts(
    item: &mut Item,
    drafts: &[StageDraft],
    at: jiff::Timestamp,
) -> Result<bool, OpError> {
    check_drafts(item, drafts)?;
    let mut ids: Vec<String> = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let id = match &draft.id {
            Some(id) => id.clone(),
            None => std::iter::repeat_with(|| fresh_id(item))
                .find(|id| !ids.contains(id))
                .unwrap_or_default(),
        };
        ids.push(id);
    }
    let id_of: BTreeMap<&str, &str> = drafts
        .iter()
        .map(|d| d.key.as_str())
        .zip(ids.iter().map(String::as_str))
        .collect();
    let t = todo(item)?;
    let removed: BTreeSet<String> = t
        .stages
        .iter()
        .filter(|old| !ids.contains(&old.id))
        .map(|old| old.id.clone())
        .collect();
    let mut stages = Vec::with_capacity(drafts.len());
    for (draft, id) in drafts.iter().zip(&ids) {
        let mut needs: Vec<String> = draft
            .needs
            .iter()
            .map(|need| id_of[need.as_str()].to_owned())
            .collect();
        needs.sort_unstable();
        needs.dedup();
        let name = draft.name.trim().to_owned();
        stages.push(match draft.id.as_deref().and_then(|id| t.stage(id)) {
            Some(old) => {
                let edited = old.name.trim() != name || normal_needs(old, &removed) != needs;
                Stage {
                    name,
                    needs,
                    updated: if edited { Some(at) } else { old.updated },
                    ..old.clone()
                }
            }
            None => Stage {
                id: id.clone(),
                name,
                status: StageStatus::NotStarted,
                needs,
                note: None,
                updated: Some(at),
                extra: Default::default(),
            },
        });
    }
    let unchanged = t.stages.len() == stages.len()
        && t.stages.iter().zip(&stages).all(|(old, new)| {
            Stage {
                name: old.name.trim().to_owned(),
                needs: normal_needs(old, &removed),
                ..old.clone()
            } == *new
        });
    if !unchanged {
        t.stages = stages;
    }
    Ok(!unchanged)
}

// The needs of a stored stage as the op writes them: sorted, without repeats, and without the
// stages that the draft removes (the shared write path drops those).
fn normal_needs(stage: &Stage, removed: &BTreeSet<String>) -> Vec<String> {
    let mut needs: Vec<String> = stage
        .needs
        .iter()
        .filter(|need| !removed.contains(*need))
        .cloned()
        .collect();
    needs.sort_unstable();
    needs.dedup();
    needs
}

// The refusals that need no write path, in the order of DESIGN.md §5.4: the item is a todo, the
// list is not empty, every key is there once, every id is a stage of the item and named once,
// and then, row by row, every need is a key, no need is the stage itself and the needs do not
// grow past the limit. A key names the row of the draft (`todo.stages[n]`), because a new stage
// has no id yet; the shared checks of `check_stages` name a stage by its id and never see a draft.
fn check_drafts(item: &mut Item, drafts: &[StageDraft]) -> Result<(), OpError> {
    let item_id = item.id;
    let t = todo(item)?;
    if drafts.is_empty() {
        return Err(OpError::LastStage);
    }
    let mut keys = BTreeSet::new();
    for (n, draft) in drafts.iter().enumerate() {
        if draft.key.is_empty() {
            return Err(invalid(&format!("todo.stages[{n}].key"), "expected a key"));
        }
        if !keys.insert(draft.key.as_str()) {
            return Err(invalid(
                &format!("todo.stages[{n}].key"),
                format!("the key {:?} is used twice", draft.key),
            ));
        }
    }
    let mut named = BTreeSet::new();
    for (n, draft) in drafts.iter().enumerate() {
        let Some(stage) = &draft.id else { continue };
        if t.stage(stage).is_none() {
            return Err(OpError::UnknownStage {
                item: item_id,
                stage: stage.clone(),
            });
        }
        if !named.insert(stage.as_str()) {
            return Err(invalid(
                &format!("todo.stages[{n}].id"),
                format!("the stage {stage:?} is named twice"),
            ));
        }
    }
    for (n, draft) in drafts.iter().enumerate() {
        let key = format!("todo.stages[{n}].needs");
        if let Some(need) = draft.needs.iter().find(|n| !keys.contains(n.as_str())) {
            return Err(invalid(
                &key,
                format!("the prerequisite {need:?} is not a stage of the list"),
            ));
        }
        // What the stage already needs is not a refusal, as in `graph::check_change`: stored
        // damage is never a reason to refuse a write (§4.3 "The lock").
        let stored = draft.id.as_deref().and_then(|id| t.stage(id));
        let stored_needs: BTreeSet<&str> = stored
            .map(|old| old.needs.iter().map(String::as_str).collect())
            .unwrap_or_default();
        if draft.needs.contains(&draft.key)
            && !stored.is_some_and(|old| stored_needs.contains(old.id.as_str()))
        {
            let name = draft.name.trim();
            let name = if name.is_empty() { &draft.key } else { name };
            return Err(invalid(
                &key,
                format!("the stage {name:?} cannot need itself"),
            ));
        }
        let distinct: BTreeSet<&str> = draft.needs.iter().map(String::as_str).collect();
        if distinct.len() > MAX_STAGE_NEEDS && distinct.len() > stored_needs.len() {
            return Err(invalid(
                &key,
                format!("at most {MAX_STAGE_NEEDS} distinct prerequisites are allowed"),
            ));
        }
    }
    Ok(())
}

/// Adds, renames, annotates, moves or removes a stage.
pub fn edit_stages(
    store: &Store,
    id: &ItemId,
    edit: StagesEdit,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    change(store, id, expect, actor, |item| {
        let at = item.updated;
        match edit {
            StagesEdit::SetNeeds { stage, mut needs } => {
                let t = todo(item)?;
                let i = stage_index(*id, t, &stage)?;
                let existing: BTreeSet<_> = t.stages.iter().map(|s| &s.id).collect();
                let previous: BTreeSet<_> = t.stages[i].needs.iter().collect();
                // Resetting this row repairs inherited dangling edges. Leave new
                // unknown ids in place for the shared transition check to reject.
                needs.retain(|id| existing.contains(id) || !previous.contains(id));
                t.stages[i].needs = needs;
                t.stages[i].updated = Some(at);
            }
            StagesEdit::Add { name, after } => {
                let stage = Stage {
                    needs: vec![],
                    id: fresh_id(item),
                    name,
                    status: StageStatus::NotStarted,
                    note: None,
                    updated: Some(at),
                    extra: Default::default(),
                };
                let t = todo(item)?;
                let i = match after {
                    Some(s) => stage_index(*id, t, &s)? + 1,
                    None => t.stages.len(),
                };
                t.stages.insert(i, stage);
            }
            StagesEdit::Rename { stage, name } => {
                let t = todo(item)?;
                let i = stage_index(*id, t, &stage)?;
                t.stages[i].name = name;
                t.stages[i].updated = Some(at);
            }
            StagesEdit::SetNote { stage, note } => {
                let t = todo(item)?;
                let i = stage_index(*id, t, &stage)?;
                t.stages[i].note = note;
                t.stages[i].updated = Some(at);
            }
            StagesEdit::Move { stage, to } => {
                let t = todo(item)?;
                let i = stage_index(*id, t, &stage)?;
                let s = t.stages.remove(i);
                t.stages.insert(to.min(t.stages.len()), s);
            }
            StagesEdit::Remove { stage } => {
                let t = todo(item)?;
                let i = stage_index(*id, t, &stage)?;
                if t.stages.len() == 1 {
                    return Err(OpError::LastStage);
                }
                t.stages.remove(i);
                // The shared write path removes inherited references to this id.
            }
        }
        Ok(None)
    })
}

/// Replaces the Markdown note on one resource.
pub fn set_resource_note(
    store: &Store,
    id: &ItemId,
    resource: &str,
    note: Option<String>,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    change(store, id, expect, actor, |item| {
        let i = resource_index(item, resource)?;
        item.resources[i].note = note;
        Ok(None)
    })
}
