use super::*;
use crate::workflow::StageDef;

fn fresh(used: &mut BTreeSet<String>) -> String {
    loop {
        let id = crate::id::short_id();
        if used.insert(id.clone()) {
            return id;
        }
    }
}

/// Applies a single edit to the observed workflow.
pub fn edit_workflow(
    store: &Store,
    slug: &str,
    edit: WorkflowEdit,
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    let path = DocPath::workflow(slug).map_err(|e| invalid("slug", e))?;
    let doc = store.read(&path)?;
    check(&path, doc.as_ref().map(|d| d.1), expect)?;
    let (bytes, hash) = doc.ok_or_else(|| OpError::UnknownWorkflow(slug.into()))?;
    let mut workflow = Workflow::parse(&bytes).map_err(|error| OpError::Unreadable {
        path: path.clone(),
        error,
    })?;
    let stages = &mut workflow.stages;
    let ids: BTreeMap<_, _> = stages
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((s.id.clone()?, i)))
        .collect();
    let count = stages.len();
    let resolve = |key: &StageKey| {
        match key {
            StageKey::Id(id) => ids.get(id).copied(),
            StageKey::Row(i) => (*i < count).then_some(*i),
        }
        .ok_or_else(|| StoreError::Stale {
            path: path.clone(),
            current: Some(hash),
        })
    };
    match edit {
        WorkflowEdit::Add { name, after } => {
            let at = after
                .as_ref()
                .map(resolve)
                .transpose()?
                .map_or(count, |i| i + 1);
            let id = (!ids.is_empty()).then(|| fresh(&mut ids.into_keys().collect()));
            stages.insert(
                at,
                StageDef {
                    id,
                    name,
                    needs: vec![],
                    description: None,
                },
            );
        }
        WorkflowEdit::Rename { stage, name } => stages[resolve(&stage)?].name = name,
        WorkflowEdit::Describe { stage, description } => {
            stages[resolve(&stage)?].description = description.filter(|s| !s.is_empty());
        }
        WorkflowEdit::Move { stage, to } => {
            let moved = stages.remove(resolve(&stage)?);
            stages.insert(to.min(stages.len()), moved);
        }
        WorkflowEdit::Remove { stage } => {
            let i = resolve(&stage)?;
            if count == 1 {
                return Err(OpError::LastStage);
            }
            if let Some(id) = stages.remove(i).id {
                for s in stages {
                    s.needs.retain(|need| need != &id);
                }
            }
        }
        WorkflowEdit::SetNeeds { stage, needs } => {
            let i = resolve(&stage)?;
            let mut rows = BTreeSet::new();
            for key in &needs {
                rows.insert(resolve(key)?);
            }
            if rows.len() != needs.len() {
                return Err(invalid(
                    &format!("stages[{i}].needs"),
                    "repeated prerequisite",
                ));
            }
            let mut used = ids.into_keys().collect();
            let stable_ids: Vec<_> = stages
                .iter_mut()
                .map(|s| s.id.get_or_insert_with(|| fresh(&mut used)).clone())
                .collect();
            stages[i].needs = rows
                .into_iter()
                .map(|row| stable_ids[row].clone())
                .collect();
        }
    }
    save_workflow(store, slug, &workflow, Expect::Hash(hash), actor)
}
