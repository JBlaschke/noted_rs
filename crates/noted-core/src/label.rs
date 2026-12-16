//! Label definitions and accessible foreground colours.

/// An RGB label colour.
#[derive(Debug, Clone, PartialEq, Eq, Copy, Hash)]
pub struct Color([u8; 3]);
/// A string that is not a valid label colour.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid label color {0:?}")]
pub struct ColorError(pub String);
/// The foreground colour for a label.
#[derive(Debug, Clone, PartialEq, Eq, Copy, Hash)]
pub enum Ink {
    Black,
    White,
}
impl Color {
    /// The red, green and blue components.
    pub fn rgb(&self) -> [u8; 3] {
        self.0
    }
    /// WCAG relative luminance.
    pub fn luminance(&self) -> f64 {
        let [r, g, b] = self.0.map(|channel| {
            let s = f64::from(channel) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }
    /// WCAG contrast ratio against another colour.
    pub fn contrast(&self, other: Color) -> f64 {
        let a = self.luminance();
        let b = other.luminance();
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    /// Black or white, whichever has the higher contrast.
    pub fn ink(&self) -> Ink {
        let l = self.luminance() + 0.05;
        if l / 0.05 >= 1.05 / l {
            Ink::Black
        } else {
            Ink::White
        }
    }
}
/// Optional colour and description for a named label.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LabelDef {
    pub color: Option<Color>,
    pub description: Option<String>,
}
/// The ordered column labels of the board.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BoardConfig {
    pub columns: Vec<String>,
}
/// Column labels of a newly configured board.
pub const DEFAULT_COLUMNS: [&str; 4] = ["todo", "doing", "blocked", "done"];
/// Default label definitions for board initialization.
pub fn default_labels() -> Vec<(String, LabelDef)> {
    [
        ("blocked", [0xd7, 0x3a, 0x4a], "Waits for something outside"),
        ("doing", [0xfb, 0xca, 0x04], "In progress"),
        ("done", [0x0e, 0x8a, 0x16], "Finished"),
        ("todo", [0xc5, 0xde, 0xf5], "Not started"),
    ]
    .into_iter()
    .map(|(name, rgb, text)| {
        (
            name.into(),
            LabelDef {
                color: Some(Color(rgb)),
                description: Some(text.into()),
            },
        )
    })
    .collect()
}
impl std::fmt::Display for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [r, g, b] = self.0;
        write!(f, "#{r:02x}{g:02x}{b:02x}")
    }
}
impl std::str::FromStr for Color {
    type Err = ColorError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let hex = s
            .strip_prefix('#')
            .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| ColorError(s.into()))?;
        let value = u32::from_str_radix(hex, 16).map_err(|_| ColorError(s.into()))?;
        let [_, r, g, b] = value.to_be_bytes();
        Ok(Color([r, g, b]))
    }
}

impl serde::Serialize for Color {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
impl<'de> serde::Deserialize<'de> for Color {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <String as serde::Deserialize>::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn colours_parse_case_insensitively_and_use_srgb_luminance() {
        let c: Color = "#0EfF67".parse().unwrap();
        assert_eq!(c.rgb(), [14, 255, 103]);
        assert_eq!(c.to_string(), "#0eff67");
        for s in [
            "000000", "#fff", "#abcdef0", "#zzzzzz", "#éffff", " #abcdef",
        ] {
            assert!(s.parse::<Color>().is_err());
        }
        assert_eq!(Color([255, 0, 0]).luminance(), 0.2126);
        assert!((Color([0; 3]).contrast(Color([255; 3])) - 21.0).abs() < 1e-12);
        assert_eq!(Color([117; 3]).ink(), Ink::White);
        assert_eq!(Color([118; 3]).ink(), Ink::Black);
    }

    proptest! {
        #[test]
        fn ink_has_the_higher_contrast_and_meets_wcag_aa(rgb in any::<[u8;3]>()) {
            let c = Color(rgb);
            let (ink, other) = match c.ink() { Ink::Black => (Color([0;3]), Color([255;3])), Ink::White => (Color([255;3]), Color([0;3])) };
            prop_assert!(c.contrast(ink) >= c.contrast(other));
            prop_assert!(c.contrast(ink) >= 4.5);
        }
    }
}
