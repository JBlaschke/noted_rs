//! Order of surviving checklist identities. Membership and stage fields are already merged.

use std::collections::{BTreeMap, BTreeSet};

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
    let mut gaps = vec![Vec::new(); anchors.len() + 1];
    // Independent additions to the same gap keep remote then local order.
    for (side, primary) in [(remote, anchors == r), (local, anchors != r)] {
        let ids: BTreeSet<_> = side.iter().copied().collect();
        let changed = !base.iter().filter(|id| ids.contains(**id)).eq(side.iter());
        let mut gap = 0;
        let mut needed = 0;
        for &id in side {
            if let Some(&i) = positions.get(id) {
                gap += 1;
                needed = needed.max(i + 1);
            } else if primary || changed {
                // All shared ids appear on both sides. This insertion's prefix must
                // still be the same set of anchors, otherwise no such gap exists.
                if needed > gap {
                    return None;
                }
                gaps[gap].push(id);
            } else {
                // Retained against a deletion solely because its fields changed: no
                // placement edit on this side. Keep the ordinary append rule.
                gaps[anchors.len()].push(id);
            }
        }
    }
    let mut result = Vec::new();
    for (i, gap) in gaps.into_iter().enumerate() {
        result.extend(gap);
        result.extend(anchors.get(i).copied());
    }
    Some(result)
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
