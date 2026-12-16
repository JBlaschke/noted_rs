// Stub of WP-101a: WP-107c implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use super::*;

// The contract carries every version and placement input explicitly.
/// Moves a card against the versions observed on the board.
#[allow(clippy::too_many_arguments)]
pub fn move_card(
    store: &Store,
    index: &Index,
    seq: u64,
    id: &ItemId,
    column: Option<&str>,
    slot: CardSlot,
    expect: Expect,
    config: &Hash,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}
/// Replaces the configured board columns.
pub fn set_columns(
    store: &Store,
    columns: &[String],
    expect: Expect,
    actor: &str,
) -> Result<Change, OpError> {
    todo!()
}
/// Initializes the board and places eligible cards.
pub fn board_init(store: &Store, config: &Hash, actor: &str) -> Result<Vec<Change>, OpError> {
    todo!()
}
