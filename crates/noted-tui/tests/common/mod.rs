use std::{fs, path::Path};

use noted_core::Store;
use noted_tui::{State, TuiOptions, app::snapshot};
use tempfile::TempDir;

/// Build a headless UI on a private copy of a fixture store.
pub fn fixture(name: &str) -> (State, Store, TempDir) {
    fn copy(src: &Path, dst: &Path) {
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let dest = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                fs::create_dir(&dest).unwrap();
                copy(&entry.path(), &dest);
            } else {
                fs::copy(entry.path(), dest).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
        dir.path(),
    );
    let store = Store::open(dir.path()).unwrap();
    let opts = TuiOptions {
        actor: "fixture@device".into(),
        ..Default::default()
    };
    (
        State::new(snapshot(&store).unwrap(), &opts, false),
        store,
        dir,
    )
}
