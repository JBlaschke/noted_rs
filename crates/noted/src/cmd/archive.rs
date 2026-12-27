//! Archive commands share one version-checked attachment path.

use crate::{Context, cli, resolve};
use anyhow::{Context as _, ensure};
use noted_archive::{ArchiveOptions, archive_url};
use noted_core::{
    Expect, Hash, ItemId, Resource, Store,
    item::{ResourceKind, address_as_pasted},
    ops,
};

/// Archive the selected resources, carrying forward only our own successful writes.
pub fn archive(ctx: &Context, args: &cli::ArchiveArgs) -> anyhow::Result<()> {
    let (store, index) = ctx.store_and_index()?;
    let id = resolve(&index, &args.item)?;
    let (item, mut hash) = ops::load_item(&store, &id)?;
    let resources: Vec<_> = item
        .resources
        .iter()
        .filter(|r| r.kind() == ResourceKind::Link)
        .filter(|r| match &args.url {
            Some(url) => r.url == *url || r.url == address_as_pasted(url),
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
            Err(e) => failures.push(format!("resource {}: {e:#}", resource.id)),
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
    expected: Hash,
) -> anyhow::Result<()> {
    let (item, hash) = ops::load_item(store, id)?;
    ensure!(hash == expected, "item changed before archiving");
    let resource = item.resource(rid).context("added link no longer exists")?;
    save(ctx, store, id, resource, expected)?;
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
    let next = ops::set_archive(
        store,
        id,
        &resource.id,
        &archived.blob,
        archived.title.as_deref(),
        Expect::Hash(expected),
        &ctx.actor(store)?,
    )?
    .hash
    .context("missing archived item version")?;
    if !ctx.global.quiet {
        println!("{} {}", resource.id, archived.blob);
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_hook_refuses_a_revision_changed_before_fetch() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::init(dir.path(), "Fixture").unwrap();
        let (id, created) = ops::create_item(
            &store,
            &noted_core::Index::build(&store).unwrap(),
            ops::NewItem {
                title: "Link".into(),
                ..Default::default()
            },
            "fixture",
        )
        .unwrap();
        let (rid, added) = ops::add_resource(
            &store,
            &id,
            ops::NewResource {
                url: "http://127.0.0.1/original".into(),
                ..Default::default()
            },
            Expect::Hash(created.hash.unwrap()),
            "fixture",
        )
        .unwrap();
        let (mut item, hash) = ops::load_item(&store, &id).unwrap();
        item.resources[0].url = "http://127.0.0.1/newer".into();
        ops::save_edited_item(&store, &id, &item.to_bytes(), hash, "other").unwrap();
        let before = ops::load_item(&store, &id).unwrap();
        let ctx = Context {
            global: Default::default(),
        };
        let err = archive_resource(&ctx, &store, &id, &rid, added.hash.unwrap()).unwrap_err();
        assert_eq!(err.to_string(), "item changed before archiving");
        assert_eq!(ops::load_item(&store, &id).unwrap(), before);
    }
}
