//! Archive commands share one version-checked attachment path.

use crate::{Context, cli, resolve};
use anyhow::{Context as _, ensure};
use noted_archive::{ArchiveOptions, archive_url};
use noted_core::{Expect, Hash, ItemId, Resource, Store, ops};

/// Archive the selected resources, carrying forward only our own successful writes.
pub fn archive(ctx: &Context, args: &cli::ArchiveArgs) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, &args.item)?;
    let (item, mut hash) = ops::load_item(&store, &id)?;
    let resources: Vec<_> = item
        .resources
        .iter()
        .filter(|r| match &args.url {
            Some(url) => r.url == *url,
            None => args.all || r.archive.is_none(),
        })
        .collect();
    ensure!(
        args.url.is_none() || !resources.is_empty(),
        "URL not found on item {id}"
    );
    let total = resources.len();
    let mut failures = Vec::new();
    for resource in resources {
        match save(ctx, &store, &id, resource, hash) {
            Ok(next) => hash = next,
            Err(e) => failures.push(format!("{}: {e:#}", resource.url)),
        }
    }
    ensure!(
        failures.is_empty(),
        "{} of {total} links archived; {}",
        total - failures.len(),
        failures.join("; ")
    );
    Ok(())
}

/// Archive the resource just added by `noted link --archive`.
pub fn archive_resource(
    ctx: &Context,
    store: &Store,
    id: &ItemId,
    rid: &str,
) -> anyhow::Result<()> {
    let (item, hash) = ops::load_item(store, id)?;
    let resource = item
        .resources
        .iter()
        .find(|r| r.id == rid)
        .context("added link no longer exists")?;
    save(ctx, store, id, resource, hash)?;
    Ok(())
}

fn save(
    ctx: &Context,
    store: &Store,
    id: &ItemId,
    resource: &Resource,
    expected: Hash,
) -> anyhow::Result<Hash> {
    let options = ArchiveOptions::from_config(&store.config()?.archive, false);
    let archived = archive_url(store, &resource.url, &options)?;
    for warning in archived.warnings {
        tracing::warn!("{warning}");
    }
    let next = if resource.archive == Some(archived.blob) {
        ensure!(
            ops::load_item(store, id)?.1 == expected,
            "item changed during archive"
        );
        expected
    } else {
        ops::set_archive(
            store,
            id,
            &resource.id,
            &archived.blob,
            archived.title.as_deref(),
            Expect::Hash(expected),
            &ctx.actor(store)?,
        )?
        .hash
        .context("missing archived item version")?
    };
    if !ctx.global.quiet {
        println!("{} {}", resource.url, archived.blob);
    }
    Ok(next)
}
