use super::*;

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
