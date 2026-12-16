//! Read-only board and label projections.

use std::{cmp::Reverse, collections::BTreeMap};

use super::{Entry, Index, ItemId, TodoState};

fn column_index(entry: &Entry, columns: &[String]) -> Option<usize> {
    columns.iter().position(|label| entry.tags.contains(label))
}

/// A board grouped by ordered columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub columns: Vec<Column>,
}
/// The label and open and closed cards of a single column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub label: Option<String>,
    pub open: Vec<ItemId>,
    pub closed: Vec<ItemId>,
}
/// Counts of items and todos carrying a label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelUse {
    pub name: String,
    pub items: usize,
    pub todos: usize,
}
impl Index {
    /// Groups and orders the cards of every column.
    pub fn board(&self, columns: &[String]) -> Board {
        let mut board = Board {
            columns: std::iter::once(None)
                .chain(columns.iter().cloned().map(Some))
                .map(|label| Column {
                    label,
                    open: Vec::new(),
                    closed: Vec::new(),
                })
                .collect(),
        };
        for entry in self.entries.values() {
            let Some(todo) = &entry.todo else { continue };
            let column = &mut board.columns[column_index(entry, columns).map_or(0, |i| i + 1)];
            if todo.state == TodoState::Open {
                column.open.push(entry.id);
            } else {
                column.closed.push(entry.id);
            }
        }
        for column in &mut board.columns {
            column.open.sort_unstable_by_key(|id| {
                let rank = self.entries[id].todo.as_ref().and_then(|t| t.rank.as_ref());
                (rank.is_none(), rank, *id)
            });
            column
                .closed
                .sort_unstable_by_key(|id| (Reverse(self.entries[id].updated), *id));
        }
        board
    }
    /// Finds a todo’s column, including the unsorted column.
    pub fn column_of(&self, id: &ItemId, columns: &[String]) -> Option<Option<String>> {
        let entry = self.get(id)?;
        entry.todo.as_ref()?;
        Some(column_index(entry, columns).map(|i| columns[i].clone()))
    }
    /// Lists labels carried by items, ordered by name.
    pub fn labels(&self) -> Vec<LabelUse> {
        let mut counts = BTreeMap::new();
        for entry in self.entries.values() {
            // Entry tags are sorted but readable damage can include duplicates.
            for labels in entry.tags.chunk_by(|a, b| a == b) {
                let count = counts.entry(&labels[0]).or_insert((0, 0));
                count.0 += 1;
                count.1 += usize::from(entry.todo.is_some());
            }
        }
        counts
            .into_iter()
            .map(|(name, (items, todos))| LabelUse {
                name: name.clone(),
                items,
                todos,
            })
            .collect()
    }
    /// Lists the items carrying a label in tree order.
    pub fn labelled(&self, label: &str) -> Vec<ItemId> {
        self.tree
            .order
            .iter()
            .copied()
            .filter(|id| self.entries[id].tags.iter().any(|tag| tag == label))
            .collect()
    }
}
