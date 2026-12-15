//! Deterministic refresh fixtures shared by the three front-end integration tests.

use noted_core::{DocPath, ItemId, Store, events, ops};

pub fn archive_events(store: &Store, id: &ItemId, rid: &str) -> usize {
    let (log, _) = store.read(&DocPath::events(id)).unwrap().unwrap();
    events::parse(&log).iter().filter(|event| {
        matches!(&event.kind, events::EventKind::Archived {resource} if resource == rid)
    }).count()
}

pub fn backdate_archive(store: &Store, id: &ItemId, rid: &str) -> usize {
    let (mut item, hash) = ops::load_item(store, id).unwrap();
    let resource = item.resources.iter_mut().find(|r| r.id == rid).unwrap();
    assert!(resource.archive.is_some());
    resource.archived_at = Some("2000-01-01T00:00:00Z".parse().unwrap());
    ops::save_edited_item(store, id, &item.to_bytes(), hash, "fixture").unwrap();
    archive_events(store, id, rid)
}
