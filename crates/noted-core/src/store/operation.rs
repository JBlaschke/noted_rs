//! Multi-document commit under the store lock. Publish undo information before the first
//! rename; after the commit decision only the journal (never document bytes) is replayed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Seek, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{ACTOR_FS, Change, CheckedDoc, Expect, Journal, Store, StoreError, fsio};
use crate::path::DocKind;
use crate::{DocPath, Hash, ItemId};

const INTENT: &str = ".noted/operation.json";
const FILES: &str = ".noted/operation-files";
const COMMITTED: &str = "committed";

// A single item rename needs no undo bytes, but its journal entry (and thus the topology
// guard) must catch up before another planner can commit, even on an already-open handle.
#[derive(Deserialize)]
#[serde(untagged)]
enum Pending {
    Item(DocPath),
    Batch(Intent),
}

pub(super) fn track_item(store: &Store, path: &DocPath) -> io::Result<PathBuf> {
    let record = intent_path(store)?;
    fsio::write_atomic(&record, &serde_json::to_vec(path)?)?;
    Ok(record)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    schema: u32,
    store: ItemId,
    head: u64,
    edits: Vec<Edit>,
    changes: Vec<Change>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    path: DocPath,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    before: Option<Hash>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    after: Option<Hash>,
}

fn damaged(reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("invalid pending operation: {reason}"),
    )
}

fn intent_path(store: &Store) -> io::Result<PathBuf> {
    fsio::file_path(store.dir(), Path::new(INTENT))
}

pub(super) fn pending(store: &Store) -> io::Result<bool> {
    intent_path(store)?.try_exists()
}

type Mutation<'a> = (CheckedDoc<'a>, Option<&'a [u8]>);

impl Intent {
    fn new(
        store: &Store,
        journal: &Journal,
        mutations: &[Mutation<'_>],
        actor: &str,
    ) -> io::Result<Self> {
        let mut edits = Vec::new();
        let mut changes = Vec::new();
        let mut seq = journal.head;
        let mut record = |path: &DocPath, hash, actor: &str| -> io::Result<()> {
            seq = seq
                .checked_add(1)
                .ok_or_else(|| io::Error::other("journal sequence exhausted"))?;
            changes.push(Change::new(seq, path, hash, actor));
            Ok(())
        };
        for (doc, _) in mutations {
            if journal.latest.get(doc.path).and_then(|c| c.hash) != doc.current {
                record(doc.path, doc.current, ACTOR_FS)?;
            }
            if doc.current != doc.proposed {
                record(doc.path, doc.proposed, actor)?;
                edits.push(Edit {
                    path: doc.path.clone(),
                    before: doc.current,
                    after: doc.proposed,
                });
            }
        }
        Ok(Self {
            schema: 1,
            store: store.inner.id,
            head: journal.head,
            edits,
            changes,
        })
    }

    fn verify(&self, store: &Store, journal: &Journal) -> io::Result<()> {
        if self.schema != 1 || self.store != store.inner.id || self.head > journal.head {
            return Err(damaged("store, schema or starting sequence does not match"));
        }
        let mut seq = self.head;
        let mut prefix = BTreeMap::new();
        for change in &self.changes {
            if seq.checked_add(1) != Some(change.seq) {
                return Err(damaged("nonconsecutive journal entries"));
            }
            seq = change.seq;
            if seq <= journal.head {
                prefix.insert(&change.path, change);
            }
        }
        if journal.head > seq
            || prefix
                .into_iter()
                .any(|(p, c)| journal.latest.get(p) != Some(c))
        {
            return Err(damaged("journal diverged from operation"));
        }
        let mut seen = BTreeSet::new();
        for edit in &self.edits {
            if edit.before == edit.after
                || !seen.insert(&edit.path)
                || (edit.path == DocPath::config() && edit.after.is_none())
            {
                return Err(damaged("invalid document edit"));
            }
        }
        Ok(())
    }
}

fn payload(
    store: &Store,
    names: &mut fsio::ExactNames,
    prefix: &str,
    n: usize,
) -> io::Result<PathBuf> {
    names.file_path(store.dir(), Path::new(&format!("{FILES}/{prefix}-{n}")))
}

// Without an intent, the staging files have no authority. Only reclaim reserved regular
// files: an unexpected user entry must not be followed or recursively removed.
fn clean_files(dir: &Path) -> io::Result<()> {
    let Some(entries) = fsio::optional(fs::read_dir(dir))? else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let known = name.to_str().is_some_and(|s| {
            s == COMMITTED
                || s.split_once('-').is_some_and(|(prefix, n)| {
                    matches!(prefix, "old" | "new") && n.parse::<usize>().is_ok()
                })
        });
        if !known || !entry.file_type()?.is_file() {
            return Err(damaged("unexpected staging entry"));
        }
        fs::remove_file(entry.path())?;
    }
    fs::remove_dir(dir)
}

/// Once recovery has retired the authoritative intent, abandoned payloads can be reclaimed.
pub(super) fn clean_inactive(store: &Store) -> io::Result<()> {
    clean_files(&fsio::dir_path(store.dir(), Path::new(FILES))?)
}

fn stage(
    store: &Store,
    names: &mut fsio::ExactNames,
    mutations: &[Mutation<'_>],
) -> Result<(), StoreError> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let changed = mutations
        .iter()
        .filter(|(doc, _)| doc.current != doc.proposed);
    for (n, (doc, bytes)) in changed.enumerate() {
        if let Some(bytes) = bytes {
            let mut new = options.open(payload(store, names, "new", n)?)?;
            new.write_all(bytes)?;
            new.sync_all()?;
            if doc.current.is_some() {
                let mut source = names
                    .open(store.dir(), Path::new(doc.path.as_str()))?
                    .ok_or_else(|| StoreError::Stale {
                        path: doc.path.clone(),
                        current: None,
                    })?;
                let mut backup = options
                    .clone()
                    .read(true)
                    .open(payload(store, names, "old", n)?)?;
                io::copy(&mut source, &mut backup)?;
                backup.sync_all()?;
                backup.rewind()?;
                let hash = fsio::hash_file(backup)?;
                if Some(hash) != doc.current {
                    return Err(StoreError::Stale {
                        path: doc.path.clone(),
                        current: Some(hash),
                    });
                }
            }
        }
    }
    Ok(())
}

// A live handle can repair a missing or malformed marker. Install that repair first and
// undo it last: reopen needs a readable marker while any other installed edit needs undo.
// Payload numbers and journal entries still refer to the original plan order.
fn install_order(edits: &[Edit]) -> impl DoubleEndedIterator<Item = (usize, &Edit)> {
    let indexed = edits.iter().enumerate();
    let marker = indexed
        .clone()
        .find(|(_, e)| e.path.kind() == DocKind::Config);
    marker
        .into_iter()
        .chain(indexed.filter(|(_, e)| e.path.kind() != DocKind::Config))
}

fn install(store: &Store, names: &mut fsio::ExactNames, edits: &[Edit]) -> Result<(), StoreError> {
    for (n, edit) in install_order(edits) {
        let expect = edit.before.map_or(Expect::Absent, Expect::Hash);
        let doc = store.check_doc(&edit.path, expect, edit.after, names)?;
        let dest = doc.dest.ok_or_else(|| damaged("destination disappeared"))?;
        if edit.after.is_some() {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(payload(store, names, "new", n)?, dest)?;
        } else {
            fs::rename(dest, payload(store, names, "old", n)?)?;
        }
        #[cfg(test)]
        super::crash_test::after_replace();
    }
    Ok(())
}

fn undo(store: &Store, edits: &[Edit]) -> Result<(), StoreError> {
    // Deletes have populated old-N names and writes consumed new-N. Start with positions
    // from this directory now, not from staging or an interrupted recovery pass.
    let mut names = fsio::ExactNames::for_bulk(edits.len() > 2);
    for (n, edit) in install_order(edits).rev() {
        let old = payload(store, &mut names, "old", n)?;
        let new = payload(store, &mut names, "new", n)?;
        // A write consumes new-N; a delete produces old-N. The rename itself records
        // progress, so an uninstalled edit cannot roll back an editor's coincident change.
        if (edit.after.is_some() && new.try_exists()?)
            || (edit.before.is_some() && !old.try_exists()?)
        {
            continue;
        }
        // A non-file, symlink, differently spelled name or removed parent is also an
        // intervening edit; do not follow or recreate it while restoring bytes.
        let dest = match names.candidate(store.dir(), Path::new(edit.path.as_str())) {
            Ok(Some(p)) => p,
            Ok(None) => continue,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => continue,
            Err(e) => return Err(e.into()),
        };
        if let Some(parent) = dest.parent()
            && !parent.try_exists()?
        {
            continue;
        }
        if let Some(after) = edit.after {
            let current = fsio::optional(File::open(&dest))?
                .map(fsio::hash_file)
                .transpose()?;
            if current != Some(after) {
                continue;
            }
            if let Some(before) = edit.before {
                if fsio::hash_file(File::open(&old)?)? != before {
                    return Err(damaged("undo bytes do not match their hash").into());
                }
                fs::rename(old, dest)?;
            } else {
                fs::rename(dest, new)?;
            }
        } else {
            // A delete moved the live inode, including any editor's open descriptor. Restore
            // its present bytes only into a vacant name; a recreated file needn't be readable.
            restore_deleted(&old, &dest)?;
        }
        #[cfg(test)]
        super::crash_test::after_replace();
    }
    Ok(())
}

fn restore_deleted(old: &Path, dest: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        match renameat_with(CWD, old, CWD, dest, RenameFlags::NOREPLACE) {
            Ok(()) | Err(Errno::EXIST) => return Ok(()),
            Err(Errno::NOSYS | Errno::NOTSUP | Errno::INVAL) => (),
            Err(e) => return Err(e.into()),
        }
    }
    // When exclusive rename is unavailable, link the original inode without replacing a
    // live name. If killed between link and unlink, retirement cleans up the staging link.
    match fs::hard_link(old, dest) {
        Ok(()) => fs::remove_file(old),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

fn finish(journal: &mut Journal, file: &mut File, intent: &Intent) -> io::Result<()> {
    let head = journal.head;
    for change in intent.changes.iter().filter(|c| c.seq > head) {
        journal.append(file, change)?;
        #[cfg(test)]
        super::crash_test::after_operation_line();
    }
    file.sync_data()
}

fn retire(intent: &Path, dir: &Path) -> io::Result<()> {
    fs::remove_file(intent)?;
    // Cleanup is no longer a commit failure. Retry it before reusing this directory.
    if let Err(e) = clean_files(dir) {
        tracing::warn!(%e, "could not remove inactive operation files");
    }
    Ok(())
}

pub(super) fn recover(
    store: &Store,
    journal: &mut Journal,
    file: &mut File,
) -> Result<(), StoreError> {
    let path = intent_path(store)?;
    let Some(saved) = fsio::optional(File::open(&path))? else {
        return Ok(());
    };
    let record = serde_json::from_reader(BufReader::new(saved)).map_err(io::Error::from)?;
    let intent = match record {
        Pending::Item(item) if item.kind() == DocKind::Item => {
            let existing = match fsio::open_exact(store.dir(), Path::new(item.as_str())) {
                Err(e) if e.kind() == io::ErrorKind::InvalidData => None,
                other => other?,
            };
            let current = existing.map(fsio::hash_file).transpose()?;
            journal.observe(file, &item, current, ACTOR_FS)?;
            return Ok(fs::remove_file(path)?);
        }
        Pending::Item(_) => return Err(damaged("expected an item path").into()),
        Pending::Batch(intent) => intent,
    };
    intent.verify(store, journal)?;
    let dir = fsio::dir_path(store.dir(), Path::new(FILES))?;
    if !dir.try_exists()? {
        return Err(damaged("missing staging directory").into());
    }
    if fsio::file_path(&dir, Path::new(COMMITTED))?.try_exists()? {
        finish(journal, file, &intent)?;
    } else {
        if journal.head != intent.head {
            return Err(damaged("uncommitted operation has journal entries").into());
        }
        undo(store, &intent.edits)?;
    }
    Ok(retire(&path, &dir)?)
}

pub(super) fn commit(
    store: &Store,
    journal: &mut Journal,
    file: &mut File,
    mutations: &[Mutation<'_>],
    actor: &str,
    names: &mut fsio::ExactNames,
) -> Result<(), StoreError> {
    let intent = Intent::new(store, journal, mutations, actor)?;
    if intent.changes.is_empty() {
        return Ok(());
    }
    let dir = fsio::dir_path(store.dir(), Path::new(FILES))?;
    clean_files(&dir)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(&dir)?;
    let path = intent_path(store)?;
    let mut prepare = || -> Result<(), StoreError> {
        stage(store, names, mutations)?;
        fsio::write_atomic(
            &path,
            &serde_json::to_vec(&intent).map_err(io::Error::from)?,
        )?;
        Ok(())
    };
    if let Err(error) = prepare() {
        clean_files(&dir)?;
        return Err(error);
    }
    if let Err(error) = install(store, names, &intent.edits).and_then(|()| {
        File::create_new(fsio::file_path(&dir, Path::new(COMMITTED))?)?;
        Ok(())
    }) {
        undo(store, &intent.edits)?;
        retire(&path, &dir)?;
        return Err(error);
    }
    finish(journal, file, &intent)?;
    Ok(retire(&path, &dir)?)
}
