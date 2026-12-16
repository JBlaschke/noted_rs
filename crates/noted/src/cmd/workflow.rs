//! `noted workflow`: `ls`, `new`, `edit`.

use crate::{
    Context,
    cli::{self, WorkflowCommand},
    edit_draft,
};
use anyhow::Context as _;
use noted_core::{DocPath, Expect, Workflow, ops};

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
        WorkflowCommand::Stages { .. } | WorkflowCommand::Stage { .. } => {
            return Err(crate::not_implemented());
        }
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
