//! Domains: the three equality laws quantify over arbitrary bytes (including
//! empty, non-UTF-8 and malformed), for every kind. The parse law uses small,
//! individually readable docs of the same kind, with or without an ancestor.
//! Item samples share an id but vary the body, title, parent, tags, stages and
//! cancellation. The item writer law uses independently ordered, nonempty stage
//! subsets and checks the id, doc bound and `Item::validate` on the written bytes.
//! Other generators vary valid top-level TOML fields, typed event
//! records (including duplicate ids), and immutable schema-1 blob descriptions.

use noted_core::config::StoreConfig;
use noted_core::events::{Event, EventKind};
use noted_core::{DocKind, Hash, Item, ItemId, Merged, StageStatus, TodoState, Workflow, merge3};
use proptest::prelude::*;

const KINDS: [DocKind; 5] = [
    DocKind::Item,
    DocKind::Events,
    DocKind::Config,
    DocKind::Workflow,
    DocKind::BlobMeta,
];
const TODO: &[u8] =
    include_bytes!("../../../tests/fixtures/store-basic/items/01M8S1XAQ5Y1WSVDHG0MDZ67K9.md");

fn bytes() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..512)
}
fn clean(bytes: &[u8]) -> Merged {
    Merged {
        bytes: bytes.to_vec(),
        conflicts: vec![],
    }
}

#[derive(Debug)]
struct Sample {
    name: String,
    body: String,
    flags: u8,
    ids: Vec<u8>,
}

fn sample() -> impl Strategy<Value = Sample> {
    (
        "[a-z]{1,8}",
        prop::collection::vec(
            prop_oneof![any::<char>(), Just('\n'), Just('\r'), Just('\0')],
            0..32,
        ),
        any::<u8>(),
        prop::collection::vec(0..8u8, 0..8),
    )
        .prop_map(|(name, chars, flags, ids)| Sample {
            name,
            body: chars.into_iter().collect(),
            flags,
            ids,
        })
}

impl Sample {
    fn doc(&self, kind: DocKind) -> Vec<u8> {
        match kind {
            DocKind::Item => {
                let mut item = Item::parse(TODO).unwrap();
                item.title.clone_from(&self.name);
                item.body.clone_from(&self.body);
                item.tags = self.ids.iter().map(|n| format!("tag{n}")).collect();
                item.parent = (self.flags & 1 == 0).then_some(ItemId::from_parts(0, 1));
                let todo = item.todo.as_mut().unwrap();
                todo.stages.rotate_left(usize::from(self.flags % 3));
                todo.stages.truncate(1 + usize::from((self.flags / 3) % 3));
                todo.stages[0].status = StageStatus::ALL[usize::from(self.flags % 5)];
                if self.flags & 2 == 0 { todo.state = TodoState::Cancelled; }
                item.normalize();
                item.to_bytes()
            }
            DocKind::Config => format!("schema=1\nid='00000000000000000000000001'\nname='{}'\n[archive]\nmax_bytes={}\n", self.name, 1 + u32::from(self.flags)).into_bytes(),
            DocKind::Workflow => format!("name='{}'\n[[stages]]\nname='stage{}'\n", self.name, self.flags).into_bytes(),
            DocKind::Events => self.ids.iter().map(|&n| Event { id: ItemId::from_parts(0, u128::from(n)), at: jiff::Timestamp::from_second(i64::from(self.flags)).unwrap(), actor: self.name.clone(), kind: EventKind::Comment { text: self.body.clone() } }.to_line()).collect::<String>().into_bytes(),
            DocKind::BlobMeta => serde_json::to_vec(&serde_json::json!({"schema":1,"sha256":Hash::of(self.body.as_bytes()),"size":self.body.len(),"media_type":"text/plain","file_name":self.name})).unwrap(),
        }
    }
}

fn parses(kind: DocKind, bytes: &[u8]) -> bool {
    match kind {
        DocKind::Item => Item::parse(bytes).is_ok(),
        DocKind::Config => StoreConfig::parse(bytes).is_ok(),
        DocKind::Workflow => Workflow::parse(bytes).is_ok(),
        DocKind::Events => bytes
            .split_inclusive(|&b| b == b'\n')
            .all(|line| serde_json::from_slice::<Event>(line).is_ok()),
        // BlobMeta is immutable, and its store implementation belongs to WP-12.
        DocKind::BlobMeta => serde_json::from_slice::<serde_json::Value>(bytes).is_ok_and(|v| {
            v["schema"] == 1
                && v["sha256"]
                    .as_str()
                    .is_some_and(|s| s.parse::<Hash>().is_ok())
                && v["size"].is_u64()
                && v["media_type"].is_string()
        }),
    }
}

proptest! {
    #[test]
    fn unchanged_remote_returns_local(base in bytes(), x in bytes()) {
        for kind in KINDS { prop_assert_eq!(merge3(kind, Some(&base), &x, &base), clean(&x)); }
    }

    #[test]
    fn unchanged_local_returns_remote(base in bytes(), y in bytes()) {
        for kind in KINDS { prop_assert_eq!(merge3(kind, Some(&base), &base, &y), clean(&y)); }
    }

    #[test]
    fn equal_sides_return_their_bytes(base in prop::option::of(bytes()), x in bytes()) {
        for kind in KINDS { prop_assert_eq!(merge3(kind, base.as_deref(), &x, &x), clean(&x)); }
    }

    #[test]
    fn readable_inputs_produce_readable_results(b in prop::option::of(sample()), l in sample(), r in sample()) {
        for kind in KINDS {
            let base = b.as_ref().map(|b| b.doc(kind));
            let (local, remote) = (l.doc(kind), r.doc(kind));
            for input in base.as_ref().into_iter().chain([&local, &remote]) {
                prop_assert!(parses(kind, input), "invalid generator for {:?}", kind);
            }
            let result = merge3(kind, base.as_deref(), &local, &remote);
            prop_assert!(parses(kind, &result.bytes), "unreadable {:?}", kind);
        }
    }

    #[test]
    fn valid_item_versions_produce_storable_item_bytes(b in prop::option::of(sample()), l in sample(), r in sample()) {
        let base = b.map(|s| s.doc(DocKind::Item));
        let (local, remote) = (l.doc(DocKind::Item), r.doc(DocKind::Item));
        let id = Item::parse(TODO).unwrap().id;
        let merged = merge3(DocKind::Item, base.as_deref(), &local, &remote);
        for bytes in base.iter().chain([&local, &remote, &merged.bytes]) {
            prop_assert!(bytes.len() as u64 <= noted_core::limits::MAX_DOC_BYTES);
            let item = Item::parse(bytes).unwrap();
            prop_assert_eq!(item.id, id);
            prop_assert!(item.validate().is_empty(), "{:?}", item.validate());
        }
    }
}
