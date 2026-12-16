// Stub of WP-101a: WP-107a implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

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
            StagesEdit::SetNeeds { .. } => todo!(),
            StagesEdit::Add { name, after } => {
                let stage = Stage {
                    // v1.1 adapter: WP-107a replaces this body.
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
    todo!()
}
