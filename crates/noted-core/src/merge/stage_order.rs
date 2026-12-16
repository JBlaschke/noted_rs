//! Order of surviving checklist identities. Membership and stage fields are already merged.

use std::collections::{BTreeMap, BTreeSet};

use super::{Conflict, Fields, Versions};

pub(super) fn entries<T: Clone>(
    key: &str,
    v: Versions<&[T]>,
    id: fn(&T) -> &str,
    same: fn(&T, &T) -> bool,
    merge_fields: fn(Versions<&T>, &mut Fields<'_>) -> T,
    conflicts: &mut Vec<Conflict>,
) -> Vec<T> {
    let mut stages = super::entries(key, v, id, same, merge_fields, conflicts);
    if v.local.iter().map(id).eq(v.remote.iter().map(id)) {
        return stages;
    }
    let surviving: BTreeSet<_> = stages.iter().map(id).collect();
    let order = v.map(|list| {
        list.iter()
            .map(id)
            .filter(|s| surviving.contains(s))
            .collect::<Vec<_>>()
    });
    if let Some(merged) = merge(
        order.base.as_deref().unwrap_or_default(),
        &order.local,
        &order.remote,
    ) {
        let positions: BTreeMap<_, _> = merged
            .into_iter()
            .enumerate()
            .map(|(i, s)| (s, i))
            .collect();
        stages.sort_by_cached_key(|s| positions[id(s)]);
    } else {
        // entries already emitted remote order followed by local-only survivors.
        conflicts.push(Conflict {
            key: format!("{key}.order"),
            local: Some(order.local.join(", ")),
            remote: Some(order.remote.join(", ")),
        });
    }
    stages
}

pub(super) fn merge<'a>(
    base: &[&'a str],
    local: &[&'a str],
    remote: &[&'a str],
) -> Option<Vec<&'a str>> {
    let local_ids: BTreeSet<_> = local.iter().copied().collect();
    let shared: BTreeSet<_> = remote
        .iter()
        .copied()
        .filter(|id| local_ids.contains(id))
        .collect();
    let common = |side: &[&'a str]| {
        side.iter()
            .copied()
            .filter(|id| shared.contains(id))
            .collect::<Vec<_>>()
    };
    let (b, l, r) = (common(base), common(local), common(remote));
    let anchors = shared_order(&b, &l, &r)?;
    let positions: BTreeMap<_, _> = anchors
        .iter()
        .copied()
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect();
    // For a shared base id this is its rank among inherited anchors. For a
    // one-sided base id it is the gap that contained it before any edits.
    let mut base_gaps = BTreeMap::new();
    let mut inherited = 0;
    for &id in base {
        base_gaps.insert(id, inherited);
        inherited += usize::from(shared.contains(id));
    }
    let mut gaps = vec![Vec::new(); anchors.len() + 1];
    let mut unplaced = Vec::new();
    // Independent additions to the same gap keep remote then local order.
    for (side, primary) in [(remote, anchors == r), (local, anchors != r)] {
        let mut base_prefix = Prefix::default();
        let mut merged_prefix = Prefix::default();
        for &id in side {
            let base_gap = base_gaps.get(id).copied();
            if let Some(&rank) = positions.get(id) {
                merged_prefix.include(rank);
                if let Some(rank) = base_gap {
                    base_prefix.include(rank);
                }
                continue;
            }
            let added_or_moved = base_gap.is_none() || base_gap != base_prefix.gap();
            match merged_prefix.gap() {
                Some(gap) if added_or_moved || primary => gaps[gap].push(id),
                None if added_or_moved => return None,
                // Retained against deletion only because its fields changed.
                _ => unplaced.push(id),
            }
        }
    }
    let mut result = Vec::new();
    for (i, gap) in gaps.into_iter().enumerate() {
        result.extend(gap);
        result.extend(anchors.get(i).copied());
    }
    result.extend(unplaced);
    Some(result)
}

// A set of distinct anchor ranks describes a gap exactly when it is 0..count.
// Its size and largest end suffice; the order within the prefix is immaterial.
#[derive(Default)]
struct Prefix {
    count: usize,
    end: usize,
}

impl Prefix {
    fn include(&mut self, rank: usize) {
        self.count += 1;
        self.end = self.end.max(rank + 1);
    }

    fn gap(&self) -> Option<usize> {
        (self.count == self.end).then_some(self.count)
    }
}

fn shared_order<'a>(
    base: &[&'a str],
    local: &[&'a str],
    remote: &[&'a str],
) -> Option<Vec<&'a str>> {
    if local == remote || remote == base {
        return Some(local.to_vec());
    }
    if local == base {
        return Some(remote.to_vec());
    }
    let n = local.len();
    let indices: BTreeMap<_, _> = local
        .iter()
        .copied()
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect();
    let mut ancestor: Vec<_> = base.iter().map(|id| indices[id]).collect();
    let inherited: BTreeSet<_> = ancestor.iter().copied().collect();
    let theirs: Vec<_> = remote.iter().map(|id| indices[id]).collect();
    let mut prefix = 0;
    for (pos, &id) in theirs.iter().enumerate() {
        if !inherited.contains(&id) {
            // A jointly inserted identity has no base position. Both sides must
            // agree on all shared ids before/after it. Its base rank is then immaterial.
            if pos != id || prefix > pos {
                return None;
            }
            ancestor.push(id);
        }
        prefix = prefix.max(id + 1);
    }
    // For two inherited ids take the side that changed their relative order. This
    // is the majority of local, remote and *reversed* base: the third vote breaks
    // a tie in favour of the change. Cycles are possible, so never pass this
    // relation to a standard sort requiring a total order.
    ancestor.reverse();
    let ranks = |order: &[usize]| {
        let mut ranks = vec![0; n];
        for (rank, &id) in order.iter().enumerate() {
            ranks[id] = rank;
        }
        ranks
    };
    let local_ranks: Vec<_> = (0..n).collect();
    let remote_ranks = ranks(&theirs);
    let reverse_ranks = ranks(&ancestor);
    let votes = [&local_ranks, &remote_ranks, &reverse_ranks];
    let mut candidate = local_ranks.clone();
    let mut scratch = vec![0; n];
    merge_sort(&mut candidate, &mut scratch, |a, b| {
        votes.iter().filter(|rank| rank[a] < rank[b]).count() >= 2
    });

    // Verify *every* pair in O(n log n). Pairwise distance counts disagreements.
    // Each split vote contributes 2 to the inter-voter distances, each unanimous
    // vote 0. A candidate meets half this sum iff it honours every majority.
    let mut distance = |order: &[usize], rank: &[usize]| {
        let mut values: Vec<_> = order.iter().map(|&id| rank[id]).collect();
        merge_sort(&mut values, &mut scratch, |a, b| a < b)
    };
    let split = distance(&theirs, &local_ranks)
        + distance(&ancestor, &local_ranks)
        + distance(&ancestor, &remote_ranks);
    let disagreements: u64 = votes.iter().map(|r| distance(&candidate, r)).sum();
    (2 * disagreements == split).then(|| candidate.into_iter().map(|id| local[id]).collect())
}

// Produces a candidate for any relation; for a total order also counts its inversions.
fn merge_sort(
    values: &mut [usize],
    scratch: &mut [usize],
    before: impl Fn(usize, usize) -> bool + Copy,
) -> u64 {
    if values.len() < 2 {
        return 0;
    }
    let mid = values.len() / 2;
    let mut count = merge_sort(&mut values[..mid], &mut scratch[..mid], before)
        + merge_sort(&mut values[mid..], &mut scratch[mid..], before);
    let (mut l, mut r) = (0, mid);
    for out in scratch.iter_mut() {
        if r == values.len() || (l < mid && before(values[l], values[r])) {
            *out = values[l];
            l += 1;
        } else {
            *out = values[r];
            r += 1;
            count += (mid - l) as u64;
        }
    }
    values.copy_from_slice(scratch);
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatible_moves_and_insertions_on_both_sides() {
        assert_eq!(
            merge(
                &["a", "b", "c", "d"],
                &["b", "a", "left", "c", "d"],
                &["a", "b", "right", "d", "c"]
            ),
            Some(vec!["b", "a", "right", "left", "d", "c"])
        );
        assert_eq!(
            merge(&["a", "b"], &["a", "left", "b"], &["b", "right", "a"]),
            None
        );
        assert_eq!(
            merge(&["a", "b"], &["a", "new", "b"], &["new", "a", "b"]),
            None
        );
    }

    #[test]
    fn survivor_placement_matches_its_relations_to_inherited_anchors() {
        let base_anchors = ["a", "b", "c"];
        // This side deleted x and reversed every inherited pair, so these are
        // the merged anchors for every permutation on the side that retained x.
        let deleted = ["c", "b", "a"];
        let same_set =
            |a: &[&str], b: &[&str]| a.len() == b.len() && a.iter().all(|id| b.contains(id));
        for order in [
            ["a", "b", "c"],
            ["a", "c", "b"],
            ["b", "a", "c"],
            ["b", "c", "a"],
            ["c", "a", "b"],
            ["c", "b", "a"],
        ] {
            for old_gap in 0..=3 {
                let mut base = base_anchors.to_vec();
                base.insert(old_gap, "x");
                for gap in 0..=3 {
                    let mut retained = order.to_vec();
                    retained.insert(gap, "x");
                    retained.push("new");

                    // Enumerate the permitted outcomes using the actual sets on
                    // each side of x, independently of the prefix-rank algorithm.
                    let mut allowed = Vec::new();
                    if same_set(&order[..gap], &deleted[..gap]) {
                        let mut positioned = deleted.to_vec();
                        positioned.insert(gap, "x");
                        positioned.push("new");
                        allowed.push(Some(positioned));
                    }
                    if same_set(&order[..gap], &base_anchors[..old_gap]) {
                        allowed.push(Some(vec!["c", "b", "a", "new", "x"]));
                    }
                    if allowed.is_empty() {
                        allowed.push(None);
                    }
                    for (l, r) in [(&retained[..], &deleted[..]), (&deleted[..], &retained[..])] {
                        assert!(
                            allowed.contains(&merge(&base, l, r)),
                            "{base:?} {l:?} {r:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn shared_orders_match_all_pairwise_decisions_or_report_a_cycle() {
        let base = ["a", "b", "c", "d"];
        let mut orders = vec![vec![]];
        for id in base {
            orders = orders
                .into_iter()
                .flat_map(|order| {
                    (0..=order.len()).map(move |i| {
                        let mut next = order.clone();
                        next.insert(i, id);
                        next
                    })
                })
                .collect();
        }
        let before = |order: &[&str], a, b| {
            order.iter().position(|&id| id == a) < order.iter().position(|&id| id == b)
        };
        for local in &orders {
            for remote in &orders {
                let exact = orders.iter().find(|candidate| {
                    base.iter().enumerate().all(|(i, &a)| {
                        base[i + 1..].iter().all(|&b| {
                            before(candidate, a, b) == (before(local, a, b) && before(remote, a, b))
                        })
                    })
                });
                assert_eq!(
                    shared_order(&base, local, remote).as_ref(),
                    exact,
                    "{local:?} {remote:?}"
                );
            }
        }
    }
}
