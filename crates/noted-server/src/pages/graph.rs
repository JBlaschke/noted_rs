// Stub of WP-101a: WP-113a implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use noted_core::{
    ItemId, Todo,
    graph::{Layout, TrackerLinks},
};
/// Renders the tracker links even when the full stage layout exceeds its bound.
pub fn tracker(
    item: &ItemId,
    todo: &Todo,
    links: &TrackerLinks<'_>,
    layout: Option<&Layout>,
) -> maud::Html {
    todo!()
}
