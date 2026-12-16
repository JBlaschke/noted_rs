//! Run under an external timer with `2000` or `1MiB` to measure a full document.
use noted_highlight::DocState;
use std::io::{self, BufRead, Write};

// After warmup, time one input newline to one output line from the parent process.
fn line_samples(javascript: bool) -> io::Result<()> {
    let mut doc = DocState::new(4096);
    let phrase = if javascript {
        doc.line("```js");
        "x=a.map(x=>x+1).filter(x=>x%2===0);"
    } else {
        "The project notes describe the next steps and record the decisions from our meeting. "
    };
    let mut text = phrase.repeat(4096 / phrase.len());
    text.extend(std::iter::repeat_n(' ', 4096 - text.len()));
    let mut output = io::stdout().lock();
    let render = || doc.clone().line(&text).len();
    writeln!(output, "{}", render())?;
    output.flush()?;
    for request in io::stdin().lock().lines() {
        request?;
        writeln!(output, "{}", render())?;
        output.flush()?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mode = std::env::args().nth(1);
    if let Some(mode @ ("prose" | "js")) = mode.as_deref() {
        return line_samples(mode == "js");
    }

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
    let body = if mode.as_deref() == Some("1MiB") {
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
    Ok(())
}
