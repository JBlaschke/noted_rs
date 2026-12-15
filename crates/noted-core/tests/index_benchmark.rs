//! Apple M4 Max, Darwin 25.6.0 arm64, APFS: 1.582614 s first build after open,
//! 2.212091958 s on repeat (10,000 entries, 1 root, 0 lost, 0 unreadable each).
//! Generation and reconcile warm the filesystem cache before both measurements.

use noted_core::{Index, ItemId, Store};
use std::{
    fs,
    time::{Duration, Instant},
};

#[test]
#[ignore = "release benchmark: generates and indexes 10,000 distinct files"]
fn build_10000() {
    let dir = tempfile::tempdir().unwrap();
    drop(Store::init(dir.path(), "benchmark").unwrap());
    let items = dir.path().join("items");
    fs::create_dir_all(&items).unwrap();
    for n in 0..10000 {
        let id = ItemId::from_parts(0, n);
        let parent = if n == 0 {
            String::new()
        } else {
            format!("parent = \"{}\"\n", ItemId::from_parts(0, (n - 1) / 4))
        };
        let doc = format!(
            "+++\nid = \"{id}\"\nkind = \"note\"\ntitle = \"Note {n}\"\n{parent}position = \"U\"\ncreated = \"1970-01-01T00:00:00Z\"\nupdated = \"1970-01-01T00:00:00Z\"\n+++\n\nBody {n}.\n"
        );
        fs::write(items.join(format!("{id}.md")), doc).unwrap();
    }
    let store = Store::open(dir.path()).unwrap();
    let mut times = Vec::new();
    for run in ["first after open", "repeat"] {
        let start = Instant::now();
        let index = Index::build(&store).unwrap();
        let elapsed = start.elapsed();
        let count = index.entries().len();
        println!(
            "{run}: {count} entries, {} roots, {} lost, {} unreadable, {elapsed:?}",
            index.roots().len(),
            index.lost().len(),
            index.unreadable().len()
        );
        assert_eq!(
            (
                count,
                index.roots().len(),
                index.lost().len(),
                index.unreadable().len()
            ),
            (10000, 1, 0, 0)
        );
        times.push(elapsed);
    }
    assert!(
        times.iter().all(|t| *t < Duration::from_secs(1)),
        "Index::build missed the one-second target: {times:?}"
    );
}
