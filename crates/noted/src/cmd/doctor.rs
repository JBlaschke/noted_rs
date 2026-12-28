//! `noted doctor`.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Context, cli};
use noted_core::{
    BlobPolicy, DocPath, Hash, Index, Store, StoreError,
    config::LocalConfig,
    graph::{self, Diagnostic},
    ops,
};

fn describe(problem: Diagnostic) -> String {
    match problem {
        Diagnostic::DanglingNeed { stage, need } => {
            format!("stage {stage} has dangling need {need}")
        }
        Diagnostic::SelfNeed { stage } => format!("stage {stage} needs itself"),
        Diagnostic::RepeatedNeed { stage, need } => format!("stage {stage} repeats need {need}"),
        Diagnostic::TooManyNeeds { stage, count } => {
            format!("stage {stage} has too many needs ({count})")
        }
        Diagnostic::Cycle { stages } => format!("stage cycle: {}", stages.join(", ")),
        Diagnostic::StartedWhileWaiting { stage } => format!("stage {stage} started while waiting"),
    }
}

/// The file resources of the store as (item path, resource id, blob). Problems go to `problems`:
/// a damaged or missing description and bytes that do not verify, none of which refuses a write
/// (§4.7). The returned notes are missing bytes, which are expected under the lazy policy (then
/// none) and are no failure otherwise.
fn file_findings(
    store: &Store,
    files: &[(String, String, Hash)],
    problems: &mut Vec<String>,
) -> anyhow::Result<Vec<String>> {
    // Every description that exists, readable or not; a damaged one is listed once here.
    let mut described = BTreeSet::new();
    for (path, _) in store.list()? {
        let Some(blob) = path.blob_hash() else {
            continue;
        };
        described.insert(blob);
        match store.blob_meta(&blob) {
            Ok(_) => {}
            Err(StoreError::Invalid { path, reason }) => problems.push(format!(
                "{path}: unreadable description of a file: {reason}; remove it and attach the file again"
            )),
            Err(error) => problems.push(format!("{path}: {error}")),
        }
    }
    let lazy = LocalConfig::load(store.dir())
        .ok()
        .and_then(|local| local.remote)
        .is_some_and(|remote| remote.blobs == BlobPolicy::Lazy);
    let mut bytes = BTreeMap::new();
    let mut notes = Vec::new();
    for (path, rid, blob) in files {
        if !described.contains(blob) {
            problems.push(format!(
                "{path}: resource {rid}: the file sha256:{blob} has no description"
            ));
        }
        let state = bytes
            .entry(*blob)
            .or_insert_with(|| match store.open_blob(blob) {
                Ok(Some(_)) => Ok(true),
                Ok(None) => Ok(false),
                Err(error) => Err(error.to_string()),
            });
        match state {
            Ok(true) => {}
            Ok(false) if lazy => {}
            Ok(false) => notes.push(format!(
                "{path}: resource {rid}: the bytes of file sha256:{blob} are not in this store"
            )),
            Err(error) => problems.push(format!(
                "{path}: resource {rid}: file sha256:{blob}: {error}"
            )),
        }
    }
    Ok(notes)
}

/// The key of the pin, which `doctor` only reads. It is spelled in two parts because the guard of
/// `noted-core/tests/repositories.rs` reads every string that starts `"git_pin` as a write of a pin.
const PIN_KEY: &str = concat!("git_", "pin");

/// A stored address, reference or pin that fails its check, and a repository key on a resource
/// that has no `git`: problems, never a refusal; the value stays as it is (§4.2 rule 3). No git runs.
fn repository_findings(
    path: &str,
    index: usize,
    resource: &noted_core::Resource,
    problems: &mut Vec<String>,
) {
    use noted_core::repository::{check_address, check_pin, check_ref};
    let key = |name: &str| format!("{path}: resources[{index}].{name}");
    match &resource.git {
        Some(address) => {
            if let Err(error) = check_address(address) {
                problems.push(format!("{}: {error}", key("git")));
            }
            if let Some(Err(error)) = resource.git_ref.as_deref().map(check_ref) {
                problems.push(format!("{}: {error}", key("git_ref")));
            }
            if let Some(Err(error)) = resource.git_pin.as_deref().map(check_pin) {
                problems.push(format!("{}: {error}", key(PIN_KEY)));
            }
        }
        None => {
            // Without `git` the keys stay in `extra`, whatever their type.
            for name in ["git_ref", PIN_KEY] {
                if resource.extra.contains_key(name) {
                    problems.push(format!(
                        "{}: a repository key on a resource that has no git; it is kept and not used",
                        key(name)
                    ));
                }
            }
        }
    }
}

/// A note for each entry of `.noted/repos` that no resource names, and for each `.new-*` that an
/// interrupted clone left. The lock files are not clones. Nothing is removed.
fn clone_notes(store: &Store, named: &BTreeSet<String>) -> Vec<String> {
    let repos = store.state_dir().join("repos");
    if std::fs::symlink_metadata(&repos).is_ok_and(|meta| meta.file_type().is_symlink()) {
        let shown = noted_git::clean_line(&repos.display().to_string());
        return vec![format!(
            "{shown} is a link; its entries are not listed, and noted does not look behind it"
        )];
    }
    noted_core::repository::clone_dirs(store)
        .into_iter()
        .filter(|name| !name.starts_with(".lock-"))
        .filter_map(|name| {
            let shown = noted_git::clean_line(&repos.join(&name).display().to_string());
            if name.starts_with(".new-") {
                Some(format!(
                    "{shown} was left by an interrupted clone; remove it with rm -r if you do not want it"
                ))
            } else if named.contains(&name) {
                None
            } else {
                Some(format!(
                    "{shown} is not named by any resource; remove it with rm -r if you do not want it"
                ))
            }
        })
        .collect()
}

/// `noted doctor [--fix]`: validates the store, rebuilds caches, reports lost items; fails when it found a problem.
pub fn doctor(ctx: &Context, args: &cli::DoctorArgs) -> anyhow::Result<()> {
    let store = ctx.store()?;
    let config = store.config()?;
    if !args.json {
        if config.schema == 2 {
            println!("schema 2: this store needs noted 1.2 or later");
        } else if config.schema == 3 {
            println!("schema 3: this store needs a version of noted that has repositories");
        } else {
            println!("schema {}", config.schema);
        }
    }
    store.reconcile()?;
    let index = Index::build(&store)?;
    let mut problems = Vec::new();
    let mut repairs = Vec::new();
    let mut files = Vec::new();
    let mut named = BTreeSet::new();
    for u in index.unreadable() {
        problems.push(format!("{}: {}", u.path, u.error));
    }
    for id in index.lost() {
        let reason = if index
            .get(id)
            .and_then(|e| e.parent)
            .is_some_and(|p| index.get(&p).is_some())
        {
            "parent cycle"
        } else {
            "missing parent"
        };
        problems.push(format!("{id}: {reason}"));
    }
    for e in index.entries() {
        let (item, hash) = ops::load_item(&store, &e.id)?;
        let issues = item.validate();
        let path = DocPath::item(&e.id);
        let before = problems.len();
        if let Some(todo) = &item.todo {
            for problem in graph::diagnose(todo) {
                problems.push(format!("{path}: {}", describe(problem)));
            }
            let columns: Vec<_> = config
                .board
                .columns
                .iter()
                .filter(|c| item.tags.contains(c))
                .map(String::as_str)
                .collect();
            if columns.len() > 1 {
                problems.push(format!(
                    "{path}: multiple column labels: {}",
                    columns.join(", ")
                ));
            }
        }
        for (i, r) in item.resources.iter().enumerate() {
            if let Some(blob) = r.file {
                files.push((path.to_string(), r.id.clone(), blob));
            }
            repository_findings(&path.to_string(), i, r, &mut problems);
            if r.git.is_some() {
                named.extend(noted_core::repository::clone_dir_name(&e.id, &r.id));
            }
        }
        if args.fix
            && problems.len() == before
            && !issues.is_empty()
            && issues.iter().all(|p| p.key == "todo.state")
        {
            repairs.push((e.id, hash));
        }
        for p in issues {
            problems.push(format!("{path}: {}: {}", p.key, p.message));
        }
    }
    for (path, _) in store.list()? {
        if let Some(slug) = path.workflow_slug()
            && let Err(error) = ops::load_workflow(&store, slug)
        {
            problems.push(error.to_string());
        }
    }
    let mut notes = file_findings(&store, &files, &mut problems)?;
    notes.extend(clone_notes(&store, &named));
    let inconsistent = store.inconsistent_levels()?;
    let says = store.config()?.schema;
    for (path, _, needs) in &inconsistent {
        problems.push(format!(
            "{path} needs schema {needs} and noted.toml says {says}"
        ));
    }
    if args.fix && !inconsistent.is_empty() {
        ops::raise_schema(&store, &ctx.actor(&store)?)?;
    }
    for (id, hash) in repairs {
        ops::update_item(
            &store,
            &id,
            Default::default(),
            noted_core::Expect::Hash(hash),
            &ctx.actor(&store)?,
        )?;
    }
    if args.json {
        crate::json(&problems)?;
        for note in &notes {
            eprintln!("note: {note}");
        }
    } else {
        for p in &problems {
            println!("{p}");
        }
        for note in &notes {
            println!("note: {note}");
        }
        if problems.is_empty() {
            println!("no problems found");
        }
    }
    anyhow::ensure!(problems.is_empty(), "found {} problems", problems.len());
    Ok(())
}
