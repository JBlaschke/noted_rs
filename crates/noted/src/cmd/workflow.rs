//! Workflow listings, file editing and individual stage changes.

use super::todo::{stage_row, stage_text};
use crate::cli::WorkflowStageCommand;
use crate::{
    Context,
    cli::{self, WorkflowCommand},
    edit_draft,
};
use anyhow::Context as _;
use noted_core::{
    DocPath, Expect, Workflow,
    ops::{self, StageKey, WorkflowEdit},
};

/// `noted workflow …`.
pub fn workflow(ctx: &Context, args: &cli::WorkflowArgs) -> anyhow::Result<()> {
    let (store, slug, source, expect) = match &args.command {
        WorkflowCommand::Ls { json } => {
            let store = ctx.store()?;
            let list = ops::list_workflows(&store)?;
            if *json {
                return crate::json(&list);
            }
            for (slug, w) in list {
                println!("{slug}  {}", w.name);
            }
            return Ok(());
        }
        WorkflowCommand::Stages { slug, json } => {
            let store = ctx.store()?;
            let (workflow, _) = ops::load_workflow(&store, slug)?.context("workflow not found")?;
            if *json {
                let rows: Vec<_> = workflow
                    .stages
                    .iter()
                    .enumerate()
                    .map(|(i, stage)| {
                        serde_json::json!({
                            "number": i + 1,
                            "id": stage.id,
                            "name": stage.name,
                            "needs": stage.needs,
                        })
                    })
                    .collect();
                return crate::json(&rows);
            }
            for (i, s) in workflow.stages.iter().enumerate() {
                println!(
                    "{}  {}  {}  needs: {}",
                    i + 1,
                    s.id.as_deref().unwrap_or("-"),
                    s.name,
                    s.needs.join(", ")
                );
            }
            return Ok(());
        }
        WorkflowCommand::Stage { slug, command } => return edit_stage(ctx, slug, command),
        WorkflowCommand::New { slug } => {
            let store = ctx.store()?;
            anyhow::ensure!(
                ops::load_workflow(&store, slug)?.is_none(),
                "workflow {slug} already exists"
            );
            (
                store,
                slug,
                Workflow {
                    name: slug.clone(),
                    ..Workflow::simple()
                }
                .to_bytes(),
                Expect::Absent,
            )
        }
        WorkflowCommand::Edit { slug } => {
            let store = ctx.store()?;
            let (bytes, hash) = store
                .read(&DocPath::workflow(slug)?)?
                .context("workflow not found")?;
            (store, slug, bytes, Expect::Hash(hash))
        }
    };
    let actor = ctx.actor(&store)?;
    edit_draft(&store, &source, "workflow.toml", |bytes| {
        let workflow = Workflow::parse(bytes)?;
        if let Expect::Hash(hash) = expect
            && bytes == source
        {
            let path = DocPath::workflow(slug)?;
            let current = store.read(&path)?.map(|(_, hash)| hash);
            if current != Some(hash) {
                return Err(
                    ops::OpError::Store(noted_core::StoreError::Stale { path, current }).into(),
                );
            }
            return Ok(());
        }
        ops::save_workflow(&store, slug, &workflow, expect, &actor)?;
        Ok(())
    })
}

fn edit_stage(ctx: &Context, slug: &str, command: &WorkflowStageCommand) -> anyhow::Result<()> {
    let store = ctx.store()?;
    let (workflow, hash) = ops::load_workflow(&store, slug)?.context("workflow not found")?;
    let actor = ctx.actor(&store)?;
    let stages = &workflow.stages;
    let row = |r: &str| stage_row(stages.iter().map(|s| (s.id.as_deref(), s.name.as_str())), r);
    let key_at = |i: usize| stages[i].id.clone().map_or(StageKey::Row(i), StageKey::Id);
    let key = |r: &str| row(r).map(key_at);
    let edit = |op| -> anyhow::Result<()> {
        ops::edit_workflow(&store, slug, op, Expect::Hash(hash), &actor)?;
        Ok(())
    };
    edit(match command {
        WorkflowStageCommand::Add { name, after } => WorkflowEdit::Add {
            name: name.clone(),
            after: after.as_deref().map(key).transpose()?,
        },
        WorkflowStageCommand::Rename { n, name } => WorkflowEdit::Rename {
            stage: key(n)?,
            name: name.clone(),
        },
        WorkflowStageCommand::Describe { n, text } => {
            let i = row(n)?;
            return stage_text(
                &store,
                stages[i].description.as_deref(),
                text.as_deref(),
                |description| {
                    edit(WorkflowEdit::Describe {
                        stage: key_at(i),
                        description,
                    })
                },
            );
        }
        WorkflowStageCommand::Needs { n, m } => WorkflowEdit::SetNeeds {
            stage: key(n)?,
            needs: m.iter().map(|r| key(r)).collect::<anyhow::Result<_>>()?,
        },
        WorkflowStageCommand::Mv { n, to } => WorkflowEdit::Move {
            stage: key(n)?,
            to: to
                .checked_sub(1)
                .filter(|i| *i < stages.len())
                .context("stage number out of range")?,
        },
        WorkflowStageCommand::Rm { n } => WorkflowEdit::Remove { stage: key(n)? },
    })
}
