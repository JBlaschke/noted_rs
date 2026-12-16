// Stub of WP-101a: WP-105 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use super::{Index, ItemId};
/// A board grouped by ordered columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub columns: Vec<Column>,
}
/// The label and open and closed cards of a single column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub label: Option<String>,
    pub open: Vec<ItemId>,
    pub closed: Vec<ItemId>,
}
/// Counts of items and todos carrying a label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelUse {
    pub name: String,
    pub items: usize,
    pub todos: usize,
}
impl Index {
    /// Groups and orders the cards of every column.
    pub fn board(&self, columns: &[String]) -> Board {
        todo!()
    }
    /// Finds a todo’s column, including the unsorted column.
    pub fn column_of(&self, id: &ItemId, columns: &[String]) -> Option<Option<String>> {
        todo!()
    }
    /// Lists labels carried by items, ordered by name.
    pub fn labels(&self) -> Vec<LabelUse> {
        todo!()
    }
    /// Lists the items carrying a label in tree order.
    pub fn labelled(&self, label: &str) -> Vec<ItemId> {
        todo!()
    }
}
