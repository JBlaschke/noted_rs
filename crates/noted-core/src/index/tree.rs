//! The tree part of the index: roots, children, lost items, ancestors and roll-ups.

use crate::{Entry, ItemId, Progress, TodoState};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Default)]
pub(super) struct Tree {
    pub roots: Vec<ItemId>,
    pub lost: Vec<ItemId>,
    pub order: Vec<ItemId>,
    pub parents: HashMap<ItemId, ItemId>,
    pub children: HashMap<ItemId, Vec<ItemId>>,
    pub progress: HashMap<ItemId, Progress>,
}

impl Tree {
    pub(super) fn build(entries: &BTreeMap<ItemId, Entry>) -> Self {
        let mut tree = Tree::default();
        let mut visited = HashSet::new();
        let mut lost = HashSet::new();
        let mut chain = Vec::new();
        for &start in entries.keys() {
            chain.clear();
            let mut id = start;
            while visited.insert(id) {
                chain.push(id);
                let Some(parent) = entries[&id].parent else {
                    break;
                };
                if !entries.contains_key(&parent) {
                    lost.insert(id);
                    break;
                }
                id = parent;
                if visited.contains(&id) {
                    // A previously finished chain is harmless. Only a loop in this walk is lost.
                    if let Some(first) = chain.iter().position(|n| *n == id) {
                        lost.extend(&chain[first..]);
                    }
                    break;
                }
            }
        }
        for (&id, entry) in entries {
            if lost.contains(&id) {
                tree.lost.push(id);
            } else if let Some(parent) = entry.parent {
                tree.parents.insert(id, parent);
                tree.children.entry(parent).or_default().push(id);
            } else {
                tree.roots.push(id);
            }
            if entry
                .todo
                .as_ref()
                .is_some_and(|t| t.state != TodoState::Cancelled)
            {
                tree.progress.insert(id, entry.progress);
            }
        }
        for siblings in tree
            .children
            .values_mut()
            .chain(std::iter::once(&mut tree.roots))
        {
            siblings.sort_by_key(|id| (&entries[id].position, *id));
        }
        let mut stack: Vec<_> = tree.roots.iter().chain(&tree.lost).rev().copied().collect();
        while let Some(id) = stack.pop() {
            tree.order.push(id);
            if let Some(children) = tree.children.get(&id) {
                stack.extend(children.iter().rev());
            }
        }
        for id in tree.order.iter().rev() {
            if let Some(parent) = tree.parents.get(id)
                && let Some(progress) = tree.progress.get(id).copied()
            {
                tree.progress.entry(*parent).or_default().add(progress);
            }
        }
        tree
    }
}
