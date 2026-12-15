//! The progress bar: `▰▰▰▱▱ 3/5`, in ASCII `###.. 3/5` (§9).

// Stub of WP-00: WP-20 implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

use noted_core::Progress;

use crate::theme::Theme;

/// The default number of cells of a bar.
pub const CELLS: u16 = 5;

/// A bar of `cells` cells. The number of filled cells is `done * cells / total` rounded down,
/// but at least one when anything is done and all only when everything is done. An empty
/// progress (0/0) gives an empty string.
pub fn bar(progress: Progress, cells: u16, theme: &Theme) -> String {
    todo!()
}

/// The text `done/total`, for example `3/5`; an empty string for an empty progress.
pub fn label(progress: Progress) -> String {
    todo!()
}
