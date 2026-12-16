//! Set membership for item labels and stage prerequisites (§7.3).

use std::collections::BTreeSet;

pub(super) fn merge(base: &[String], local: &[String], remote: &[String]) -> Vec<String> {
    let base: BTreeSet<_> = base.iter().collect();
    let local: BTreeSet<_> = local.iter().collect();
    let remote: BTreeSet<_> = remote.iter().collect();
    local
        .union(&remote)
        .filter(|id| !base.contains(*id) || (local.contains(*id) && remote.contains(*id)))
        .map(|&s| s.clone())
        .collect()
}
