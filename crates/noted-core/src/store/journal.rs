//! The append-only journal. All file access and sequence allocation here is under the store lock.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::mpsc::Sender;

use super::{Change, ChangePage, fsio};
use crate::hash::Hash;
use crate::limits::MAX_CHANGE_PAGE;
use crate::path::DocPath;

#[derive(Default, Debug)]
pub(super) struct Journal {
    pub head: u64,
    pub latest: BTreeMap<DocPath, Change>,
    pub subscribers: Vec<Sender<Change>>,
    pub watching: bool,
    offset: u64,
}

impl Journal {
    /// Tail everything committed by other handles since we last held the lock. Only a final
    /// unterminated line can be discarded: a malformed committed line is a storage error.
    pub fn refresh(&mut self, root: &Path) -> io::Result<File> {
        let path = fsio::file_path(root, Path::new(".noted/changes.jsonl"))?;
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let meta = file.metadata()?;
        #[cfg(unix)]
        if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
            return Err(io::Error::other("journal must not have other hard links"));
        }
        if meta.len() < self.offset {
            return Err(io::Error::other(
                "journal was truncated while the store was open",
            ));
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::new(&mut file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = reader.read_until(b'\n', &mut line)?;
            if n == 0 {
                break;
            }
            if !line.ends_with(b"\n") {
                reader.get_mut().set_len(self.offset)?;
                reader.seek(SeekFrom::Start(self.offset))?;
                break;
            }
            let change: Change = serde_json::from_slice(&line)?;
            if Some(change.seq) != self.head.checked_add(1) {
                return Err(io::Error::other("journal sequence is not consecutive"));
            }
            self.record(&change, n);
        }
        Ok(file)
    }

    fn record(&mut self, change: &Change, bytes: usize) {
        self.offset += bytes as u64;
        self.head = change.seq;
        self.latest.insert(change.path.clone(), change.clone());
        self.subscribers
            .retain(|tx| tx.send(change.clone()).is_ok());
    }

    /// Append only when the observed state differs from the last journaled state.
    pub fn observe(
        &mut self,
        file: &mut File,
        path: &DocPath,
        hash: Option<Hash>,
        actor: &str,
    ) -> io::Result<Option<Change>> {
        if self.latest.get(path).and_then(|c| c.hash) == hash {
            return Ok(None);
        }
        let seq = self
            .head
            .checked_add(1)
            .ok_or_else(|| io::Error::other("journal sequence exhausted"))?;
        let change = Change::new(seq, path, hash, actor);
        self.append(file, &change)?;
        Ok(Some(change))
    }

    /// Append the next change, including one already allocated by a committed operation.
    pub(super) fn append(&mut self, file: &mut File, change: &Change) -> io::Result<()> {
        if Some(change.seq) != self.head.checked_add(1) {
            return Err(io::Error::other("journal sequence is not consecutive"));
        }
        let mut line = serde_json::to_vec(change)?;
        line.push(b'\n');
        file.write_all(&line)?;
        file.sync_data()?;
        self.record(change, line.len());
        Ok(())
    }

    pub fn page(&self, since: u64, limit: usize) -> ChangePage {
        let mut changes: Vec<_> = self.latest.values().filter(|c| c.seq > since).collect();
        changes.sort_unstable_by_key(|c| c.seq);
        let limit = limit.min(MAX_CHANGE_PAGE);
        let more = changes.len() > limit;
        changes.truncate(limit);
        ChangePage {
            seq: changes.last().map_or(since, |c| c.seq),
            more,
            changes: changes.into_iter().cloned().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_page_obeys_the_system_limit() {
        let mut journal = Journal::default();
        for n in 1..=MAX_CHANGE_PAGE + 1 {
            let path = DocPath::workflow(&format!("test-{n}")).unwrap();
            journal.record(&Change::new(n as u64, &path, None, "test"), 0);
        }
        let first = journal.page(0, usize::MAX);
        assert_eq!(first.changes.len(), MAX_CHANGE_PAGE);
        assert_eq!(first.seq, MAX_CHANGE_PAGE as u64);
        assert!(first.more);
        let last = journal.page(first.seq, usize::MAX);
        assert_eq!(last.changes.len(), 1);
        assert!(!last.more);
    }
}
