//! Run under an external timer with `2000` or `1MiB` to measure a full document.
use noted_highlight::DocState;
fn main() {
    let unit = [
        ("rust", "fn square(x: i32) -> i32 { x * x }"),
        ("python", "def square(x): return x * x"),
        ("toml", "title = \"my document\" # a comment"),
        ("sh", "echo \"$HOME\" # a comment"),
        ("c", "int square(int x) { return x * x; }"),
    ]
    .map(|(lang, line)| {
        format!(
            "## Example\nA short paragraph with **emphasis** and `code`.\n```{lang}\n{line}\n```\n"
        )
    })
    .concat();
    let body = if std::env::args().nth(1).as_deref() == Some("1MiB") {
        let mut s = unit.repeat((1 << 20) / unit.len() + 1);
        s.truncate(1 << 20);
        s
    } else {
        unit.repeat(80)
    };
    let mut doc = DocState::new(4096);
    for line in body.lines() {
        std::hint::black_box(doc.line(line));
    }
}
