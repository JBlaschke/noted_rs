//! Model, file formats, store, index, merge and operations of `noted`.
//!
//! This crate has no network and no async code. The contract is `docs/DESIGN.md`: the store
//! format is §4, the interfaces are §5.1 to §5.4.

#![forbid(unsafe_code)]

pub mod config;
pub mod events;
pub mod frontmatter;
pub mod graph;
pub mod hash;
pub mod id;
pub mod index;
pub mod item;
pub mod label;
pub mod limits;
pub mod merge;
pub mod ops;
pub mod path;
pub mod position;
pub mod proto;
pub mod repository;
pub mod store;
pub mod todo;
pub mod workflow;

pub use config::BlobPolicy;
pub use hash::{Hash, HashError, Hasher};
pub use id::{IdError, ItemId, short_id};
pub use index::{
    Board, Column, DueFilter, Entry, HitField, Index, ItemFilter, ItemRow, ItemRows, ItemSort,
    ItemState, LabelUse, Preset, RefError, SearchHit, TodoFilter, TodoSort, TodoSummary, TodoView,
    Unreadable, WorkState, work_state,
};
pub use item::{FormatError, Item, Kind, Problem, Resource};
pub use label::{BoardConfig, Color, ColorError, Ink, LabelDef};
pub use merge::{Conflict, Merged, merge3};
pub use path::{DocKind, DocPath, PathError};
pub use position::{PosKey, PosKeyError};
pub use store::{BlobMeta, BlobWriter, Change, ChangePage, Expect, Store, StoreError};
pub use todo::{Progress, Stage, StageStatus, Todo, TodoState};
pub use workflow::{StageDef, Workflow};
