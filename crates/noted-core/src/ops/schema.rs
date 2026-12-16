// Stub of WP-101a: WP-102c implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use super::*;
use crate::config::StoreConfig;
pub fn load_config(store: &Store) -> Result<(StoreConfig, Hash), OpError> {
    // v1.1 adapter: WP-102c replaces this body.
    let (bytes, hash) = store
        .read(&DocPath::config())?
        .ok_or_else(|| StoreError::NotAStore(store.dir().to_owned()))?;
    Ok((crate::store::parse_config(&bytes)?, hash))
}
pub fn raise_schema(store: &Store, actor: &str) -> Result<Option<Change>, OpError> {
    todo!()
}
