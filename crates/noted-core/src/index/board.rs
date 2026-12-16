// Stub of WP-101a: WP-105 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use super::{Index, ItemId};
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub columns: Vec<Column>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub label: Option<String>,
    pub open: Vec<ItemId>,
    pub closed: Vec<ItemId>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelUse {
    pub name: String,
    pub items: usize,
    pub todos: usize,
}
impl Index {
    pub fn board(&self, columns: &[String]) -> Board {
        todo!()
    }
    pub fn column_of(&self, id: &ItemId, columns: &[String]) -> Option<Option<String>> {
        todo!()
    }
    pub fn labels(&self) -> Vec<LabelUse> {
        todo!()
    }
    pub fn labelled(&self, label: &str) -> Vec<ItemId> {
        todo!()
    }
}
