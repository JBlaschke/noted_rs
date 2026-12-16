// Stub of WP-101a: WP-102a implements this file and removes this attribute.
#![allow(unused_variables, dead_code)]

#[derive(Debug, Clone, PartialEq, Eq, Copy, Hash)]
pub struct Color([u8; 3]);
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid label color {0:?}")]
pub struct ColorError(pub String);
#[derive(Debug, Clone, PartialEq, Eq, Copy)]
pub enum Ink {
    Black,
    White,
}
impl Color {
    pub fn rgb(&self) -> [u8; 3] {
        todo!()
    }
    pub fn luminance(&self) -> f64 {
        todo!()
    }
    pub fn contrast(&self, other: Color) -> f64 {
        todo!()
    }
    pub fn ink(&self) -> Ink {
        todo!()
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LabelDef {
    pub color: Option<Color>,
    pub description: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BoardConfig {
    pub columns: Vec<String>,
}
pub const DEFAULT_COLUMNS: [&str; 4] = ["todo", "doing", "blocked", "done"];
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
