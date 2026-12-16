/// A language supported by the shared grammar set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lang(&'static str);
/// Canonical language names and their accepted aliases.
pub const LANGUAGES: &[(&str, &[&str])] = &[
    ("rust", &["rs"]),
    ("python", &["py", "python3"]),
    ("c", &["h"]),
    (
        "cpp",
        &["c++", "cc", "cxx", "hpp", "hh", "cuda", "cu", "cuh"],
    ),
    ("javascript", &["js", "jsx", "mjs", "node"]),
    ("typescript", &["ts", "tsx"]),
    ("html", &["htm", "xml"]),
    ("css", &[]),
    ("json", &["jsonc", "json5"]),
    ("yaml", &["yml"]),
    ("sql", &["postgres", "postgresql", "psql", "pgsql"]),
    ("julia", &["jl"]),
    ("shell", &["sh", "bash", "zsh", "console", "sh-session"]),
    ("toml", &[]),
    ("diff", &["patch"]),
    ("markdown", &["md"]),
    ("java", &[]),
    ("lua", &[]),
];
impl Lang {
    /// Return the Markdown language.
    pub fn markdown() -> Self {
        Self("markdown")
    }
    /// Resolve a canonical name or alias, ignoring ASCII case.
    pub fn by_name(name: &str) -> Option<Self> {
        LANGUAGES
            .iter()
            .find(|(k, aliases)| {
                k.eq_ignore_ascii_case(name) || aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
            })
            .map(|(k, _)| Self(k))
    }
    /// Resolve the language at the start of a fence info string.
    pub fn from_info(info: &str) -> Option<Self> {
        Self::by_name(info_word(info).0)
    }
    /// Return the canonical language name.
    pub fn name(self) -> &'static str {
        self.0
    }
    pub(crate) fn extension(self) -> &'static str {
        match self.0 {
            "rust" => "rs",
            "python" => "py",
            "javascript" => "js",
            "typescript" => "ts",
            "julia" => "jl",
            "shell" => "sh",
            "markdown" => "md",
            other => other,
        }
    }
}

/// Split out the language word and the info string suffix after it.
pub(crate) fn info_word(info: &str) -> (&str, &str) {
    let info = info.trim_start();
    let info = info.strip_prefix('{').unwrap_or(info);
    let info = info.strip_prefix('.').unwrap_or(info);
    let end = info
        .find(|c: char| c.is_whitespace() || matches!(c, '{' | '}' | ','))
        .unwrap_or(info.len());
    info.split_at(end)
}
