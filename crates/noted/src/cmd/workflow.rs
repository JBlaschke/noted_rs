//! `noted workflow`: `ls`, `new`, `edit`.

use crate::{
    Context,
    cli::{self, WorkflowCommand},
    edit_draft,
};
use anyhow::Context as _;
use noted_core::{Expect, Workflow, ops};

/// `noted workflow …`.
pub fn workflow(ctx: &Context, args: &cli::WorkflowArgs) -> anyhow::Result<()> {
    let store = ctx.store()?;
    let (slug, template, expect) = match &args.command {
        WorkflowCommand::Ls { json } => {
            let list = ops::list_workflows(&store)?;
            if *json {
                return crate::json(&list);
            }
            for (slug, w) in list {
                println!("{slug}  {}", w.name);
            }
            return Ok(());
        }
        WorkflowCommand::New { slug } => {
            anyhow::ensure!(
                ops::load_workflow(&store, slug)?.is_none(),
                "workflow {slug} already exists"
            );
            (
                slug,
                Workflow {
                    name: slug.clone(),
                    ..Workflow::simple()
                },
                Expect::Absent,
            )
        }
        WorkflowCommand::Edit { slug } => {
            let (w, h) = ops::load_workflow(&store, slug)?.context("workflow not found")?;
            (slug, w, Expect::Hash(h))
        }
    };
    let actor = ctx.actor(&store)?;
    edit_draft(&template.to_bytes(), "workflow.toml", |bytes| {
        ops::save_workflow(&store, slug, &Workflow::parse(bytes)?, expect, &actor)?;
        Ok(())
    })
}
