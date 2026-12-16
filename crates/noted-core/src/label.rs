// Stub of WP-101a: WP-102a implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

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
        todo!()
    }
    /// WCAG relative luminance.
    pub fn luminance(&self) -> f64 {
        todo!()
    }
    /// WCAG contrast ratio against another colour.
    pub fn contrast(&self, other: Color) -> f64 {
        todo!()
    }
    /// Black or white, whichever has the higher contrast.
    pub fn ink(&self) -> Ink {
        todo!()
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
    todo!()
}
impl std::fmt::Display for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        todo!()
    }
}
impl std::str::FromStr for Color {
    type Err = ColorError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        todo!()
    }
}

impl serde::Serialize for Color {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        todo!()
    }
}
impl<'de> serde::Deserialize<'de> for Color {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        todo!()
    }
}
