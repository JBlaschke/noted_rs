//! The progress bar: `▰▰▰▱▱ 3/5`, in ASCII `###.. 3/5` (§9).

use noted_core::Progress;

use crate::theme::Theme;

/// The default number of cells of a bar.
pub const CELLS: u16 = 5;

/// A bar of `cells` cells. The number of filled cells is `done * cells / total` rounded down,
/// but at least one when anything is done and all only when everything is done. An empty
/// progress (0/0) gives an empty string.
pub fn bar(progress: Progress, cells: u16, theme: &Theme) -> String {
    if progress.total == 0 || cells == 0 {
        return String::new();
    }
    let filled = if progress.done >= progress.total {
        cells
    } else if progress.done == 0 {
        0
    } else {
        let fraction = u64::from(progress.done) * u64::from(cells) / u64::from(progress.total);
        (fraction as u16).max(1).min(cells - 1)
    };
    let (full, empty) = theme.bar_cells();
    full.repeat(filled.into()) + &empty.repeat((cells - filled).into())
}

/// The text `done/total`, for example `3/5`; an empty string for an empty progress.
pub fn label(progress: Progress) -> String {
    if progress.total == 0 {
        String::new()
    } else {
        format!("{}/{}", progress.done, progress.total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_forms() {
        let mut rows = vec![];
        for ascii in [false, true] {
            for (done, total) in [(0, 5), (3, 5), (5, 5), (0, 0)] {
                let p = Progress {
                    done,
                    total,
                    ..Progress::default()
                };
                // Keep both empty strings visible in the snapshot.
                rows.push(format!(
                    "{done}/{total}: {:?} {:?}",
                    bar(
                        p,
                        CELLS,
                        &Theme {
                            ascii,
                            ..Default::default()
                        }
                    ),
                    label(p)
                ));
            }
        }
        insta::assert_snapshot!(rows.join("\n"), @r######"
        0/5: "▱▱▱▱▱" "0/5"
        3/5: "▰▰▰▱▱" "3/5"
        5/5: "▰▰▰▰▰" "5/5"
        0/0: "" ""
        0/5: "....." "0/5"
        3/5: "###.." "3/5"
        5/5: "#####" "5/5"
        0/0: "" ""
        "######);
    }
}
