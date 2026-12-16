// Stub of WP-101a: WP-110a implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use noted_core::{Index, Item, events::Event, label::LabelDef};
use std::collections::BTreeMap;
/// Timeline for the loaded item.
pub fn timeline(
    item: &Item,
    events: &[Event],
    index: &Index,
    labels: &BTreeMap<String, LabelDef>,
    now: &jiff::ZonedDateTime,
) -> maud::Html {
    todo!()
}
