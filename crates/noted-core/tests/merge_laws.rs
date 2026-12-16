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
use noted_core::label::LabelDef;
use noted_core::workflow::StageDef;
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

// The same laws on schema 2 documents, also sampling graph damage that readers accept.
// Templates remain valid: prerequisite ids point to stages of lower number in any list order.
impl Sample {
    fn item_v2(&self) -> Vec<u8> {
        let mut item = Item::parse(&self.doc(DocKind::Item)).unwrap();
        let todo = item.todo.as_mut().unwrap();
        todo.rank = Some(self.name.parse().unwrap());
        let ids: Vec<_> = todo.stages.iter().map(|s| s.id.clone()).collect();
        for (i, stage) in todo.stages.iter_mut().enumerate() {
            stage.note = Some(format!("{}\n{}", self.name, self.body));
            stage.needs = self
                .ids
                .iter()
                .map(|&n| {
                    ids.get((usize::from(n) + i) % (ids.len() + 1))
                        .cloned()
                        .unwrap_or_else(|| "absent".into())
                })
                .collect();
        }
        item.normalize();
        item.to_bytes()
    }

    fn config_v2(&self) -> Vec<u8> {
        let mut config = StoreConfig::new(ItemId::from_parts(0, 1), &self.name);
        config.schema = 2;
        config.labels.insert(
            self.name.clone(),
            LabelDef {
                color: Some(format!("#00{:02x}00", self.flags).parse().unwrap()),
                description: None,
            },
        );
        for n in &self.ids {
            let column = format!("c{n}");
            if !config.board.columns.contains(&column) {
                config.board.columns.push(column);
            }
        }
        config.to_bytes()
    }

    fn workflow_v2(&self) -> Vec<u8> {
        let mut workflow = Workflow {
            name: self.name.clone(),
            description: None,
            stages: Vec::new(),
        };
        for n in std::iter::once(&0).chain(&self.ids) {
            let id = format!("s{n}");
            if workflow.stages.iter().any(|s| s.id.as_ref() == Some(&id)) {
                continue;
            }
            let needs = workflow
                .stages
                .iter()
                .filter(|s| s.id.as_ref() < Some(&id))
                .filter_map(|s| s.id.clone())
                .collect();
            workflow.stages.push(StageDef {
                id: Some(id),
                name: self.name.clone(),
                description: Some(self.body.clone()),
                needs,
            });
        }
        if self.flags % 2 == 1 {
            workflow.stages.reverse();
        }
        workflow.to_bytes()
    }

    fn label_log(&self) -> Vec<u8> {
        Event {
            id: ItemId::from_parts(0, u128::from(self.flags % 4)),
            at: jiff::Timestamp::from_second(i64::from(self.flags)).unwrap(),
            actor: "device".into(),
            kind: EventKind::Labels {
                added: vec![self.name.clone()],
                removed: vec![],
            },
        }
        .to_line()
        .into_bytes()
    }
}

proptest! {
    #[test]
    fn schema_2_merge_laws(b in sample(), l in sample(), r in sample()) {
        let id = Item::parse(TODO).unwrap().id;
        for (kind, doc) in [
            (DocKind::Item, Sample::item_v2 as fn(&Sample) -> Vec<u8>),
            (DocKind::Config, Sample::config_v2),
            (DocKind::Workflow, Sample::workflow_v2),
            (DocKind::Events, Sample::label_log),
        ] {
            let (base, local, remote) = (doc(&b), doc(&l), doc(&r));
            prop_assert_eq!(merge3(kind, Some(&base), &local, &base), clean(&local));
            prop_assert_eq!(merge3(kind, Some(&base), &base, &remote), clean(&remote));
            prop_assert_eq!(merge3(kind, Some(&base), &local, &local), clean(&local));
            for ancestor in [None, Some(base.as_slice())] {
                let merged = merge3(kind, ancestor, &local, &remote);
                for bytes in [&base, &local, &remote, &merged.bytes] {
                    prop_assert!(parses(kind, bytes));
                    prop_assert!(bytes.len() as u64 <= noted_core::limits::MAX_DOC_BYTES);
                    if kind == DocKind::Item {
                        let item = Item::parse(bytes).unwrap();
                        prop_assert!(item.validate().is_empty());
                        prop_assert_eq!(item.id, id);
                    }
                }
            }
        }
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
