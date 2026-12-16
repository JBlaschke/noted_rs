// Stub of WP-101a: WP-102c implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use super::*;
use crate::config::StoreConfig;
pub fn load_config(store: &Store) -> Result<(StoreConfig, Hash), OpError> {
    todo!()
}
pub fn raise_schema(store: &Store, actor: &str) -> Result<Option<Change>, OpError> {
    todo!()
}
