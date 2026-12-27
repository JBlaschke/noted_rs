//! What git prints and what a person is told: `clean_line`, the sentences of `repositories.md`
//! §6.9 and §7.1, and the version check.

use std::fmt;
use std::time::Duration;

use noted_core::limits;

use crate::{CloneFlags, CloneState, GitFailure, GitOutput};

/// Longest line `clean_line` gives back, in characters, the `…` included.
const MAX_LINE_CHARS: usize = 300;

/// Cleans one line of untrusted text (git's output, a stored value, a directory name) for a
/// terminal, a screen or a log: removes complete CSI and OSC sequences, then every remaining
/// control character (`U+0000`–`U+001F`, `U+007F`–`U+009F`, so an 8-bit CSI too), the line and
/// paragraph separators (`U+2028`, `U+2029`) and every format character (general category Cf:
/// the bidirectional controls, zero-width space, joiner and non-joiner, word joiner, soft
/// hyphen, byte order mark, tag characters), trims, and cuts at 300 characters with `…`. A
/// joiner holds an emoji sequence together, so such a sequence comes out as its separate emoji.
pub fn clean_line(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len().min(2 * MAX_LINE_CHARS));
    let mut osc_has_no_end = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\u{1b}' {
            match chars.get(i + 1) {
                Some('[') => {
                    if let Some(end) = csi_end(&chars, i + 2) {
                        i = end;
                        continue;
                    }
                }
                Some(']') if !osc_has_no_end => match osc_end(&chars, i + 2) {
                    Some(end) => {
                        i = end;
                        continue;
                    }
                    // No terminator after this point means none after a later start either.
                    None => osc_has_no_end = true,
                },
                _ => {}
            }
        }
        if !c.is_control() && !is_invisible(c) {
            out.push(c);
        }
        i += 1;
    }
    let trimmed = out.trim();
    if trimmed.chars().count() > MAX_LINE_CHARS {
        let mut cut: String = trimmed.chars().take(MAX_LINE_CHARS - 1).collect();
        cut.push('…');
        cut
    } else {
        trimmed.to_string()
    }
}

/// The characters that draw nothing, or that move what is around them, and that are not
/// controls: the line and paragraph separators (Zl, Zp) and every format character (Cf). The
/// standard library has no table of categories, so the ranges are written out, from the Unicode
/// Character Database 17.0.0 (170 format characters); a character that a later version adds to
/// Cf is not removed until this list is updated.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{2028}'..='\u{2029}' // Zl, Zp
            | '\u{00ad}' // soft hyphen
            | '\u{0600}'..='\u{0605}' // Arabic number signs
            | '\u{061c}' // Arabic letter mark
            | '\u{06dd}' // Arabic end of ayah
            | '\u{070f}' // Syriac abbreviation mark
            | '\u{0890}'..='\u{0891}' // Arabic pound and piastre marks
            | '\u{08e2}' // Arabic disputed end of ayah
            | '\u{180e}' // Mongolian vowel separator
            | '\u{200b}'..='\u{200f}' // zero-width space, non-joiner, joiner, LRM, RLM
            | '\u{202a}'..='\u{202e}' // embeddings and overrides
            | '\u{2060}'..='\u{2064}' // word joiner, invisible operators
            | '\u{2066}'..='\u{206f}' // isolates and deprecated format characters
            | '\u{feff}' // byte order mark, zero-width no-break space
            | '\u{fff9}'..='\u{fffb}' // interlinear annotation
            | '\u{110bd}' // Kaithi number sign
            | '\u{110cd}' // Kaithi number sign above
            | '\u{13430}'..='\u{1343f}' // Egyptian hieroglyph format controls
            | '\u{1bca0}'..='\u{1bca3}' // shorthand format controls
            | '\u{1d173}'..='\u{1d17a}' // musical symbol format controls
            | '\u{e0001}' // language tag
            | '\u{e0020}'..='\u{e007f}' // tag characters
    )
}

/// The index after a complete CSI sequence whose parameters start at `from`, if there is one.
fn csi_end(chars: &[char], from: usize) -> Option<usize> {
    let mut j = from;
    while chars
        .get(j)
        .is_some_and(|c| ('\u{30}'..='\u{3f}').contains(c))
    {
        j += 1;
    }
    while chars
        .get(j)
        .is_some_and(|c| ('\u{20}'..='\u{2f}').contains(c))
    {
        j += 1;
    }
    match chars.get(j) {
        Some(c) if ('\u{40}'..='\u{7e}').contains(c) => Some(j + 1),
        _ => None,
    }
}

/// The index after a complete OSC sequence that starts at `from`: up to `BEL` or `ESC \`.
fn osc_end(chars: &[char], from: usize) -> Option<usize> {
    let mut j = from;
    while j < chars.len() {
        match chars[j] {
            '\u{7}' => return Some(j + 1),
            '\u{1b}' if chars.get(j + 1) == Some(&'\\') => return Some(j + 2),
            _ => j += 1,
        }
    }
    None
}

/// The first seven characters of a commit id, cleaned.
pub(crate) fn short_commit(commit: &str) -> String {
    clean_line(commit).chars().take(7).collect()
}

/// `30 minutes`, `1 minute`, `45 seconds`.
pub(crate) fn duration_words(limit: Duration) -> String {
    let secs = limit.as_secs();
    let (n, unit) = if secs >= 60 && secs.is_multiple_of(60) {
        (secs / 60, "minute")
    } else {
        (secs, "second")
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

const KIB: u64 = 1 << 10;
const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// `2 GiB`, `512 MiB`, `4 KiB`; a size that is not a whole number of a unit is in bytes.
pub(crate) fn size_words(bytes: u64) -> String {
    for (unit, name) in [(GIB, "GiB"), (MIB, "MiB"), (KIB, "KiB")] {
        if bytes >= unit && bytes.is_multiple_of(unit) {
            return format!("{} {name}", bytes / unit);
        }
    }
    format!("{bytes} bytes")
}

/// The size as `--max-size` reads it: `8G`, `500M`, `16K`.
fn size_arg(bytes: u64) -> String {
    for (unit, letter) in [(GIB, 'G'), (MIB, 'M'), (KIB, 'K')] {
        if bytes >= unit && bytes.is_multiple_of(unit) {
            return format!("{}{letter}", bytes / unit);
        }
    }
    bytes.to_string()
}

/// The sentence for a clone that passed its size limit.
pub(crate) fn too_big_sentence(limit: u64) -> String {
    let suggestion = limit.saturating_mul(4).min(limits::CLONE_MAX_SIZE_CEILING);
    format!(
        "the clone passed {} and was stopped; use --depth 1, or --max-size {}",
        size_words(limit),
        size_arg(suggestion)
    )
}

/// What `explain` needs to name the host, the reference and the command in a sentence.
#[derive(Debug, Clone, Copy)]
pub struct Explain<'a> {
    /// The host of the address (`Repository::host`), or `""` when there is none.
    pub host: &'a str,
    /// The branch or tag of the resource.
    pub git_ref: Option<&'a str>,
    /// The item id, for the command in the log-in sentence.
    pub item: &'a str,
    /// The resource id, for the same command.
    pub rid: &'a str,
}

/// The sentence for a call that failed, from git's English text (`LC_ALL=C`); the first row of
/// `repositories.md` §6.9 that matches wins, anything else is `git failed (exit N): ` and the
/// last cleaned lines (at most `GIT_MESSAGE_LINES`). Never panics on any text.
pub fn explain(output: &GitOutput, ctx: &Explain<'_>) -> GitFailure {
    let lines: Vec<String> = output
        .stderr_tail
        .iter()
        .map(|line| clean_line(line))
        .filter(|line| !line.is_empty())
        .collect();
    GitFailure::Git(sentence(output.code, &lines, ctx))
}

fn sentence(code: Option<i32>, lines: &[String], ctx: &Explain<'_>) -> String {
    let any = |needles: &[&str]| {
        lines
            .iter()
            .any(|line| needles.iter().any(|needle| line.contains(needle)))
    };
    let host = match clean_line(ctx.host) {
        host if host.is_empty() => "the host".to_string(),
        host => host,
    };
    if any(&[
        "Authentication failed",
        "could not read Username",
        "could not read Password",
        "Permission denied (publickey",
    ]) {
        return format!(
            "git could not log in to {host} (it needs a key or a password); where git can ask, run: noted repo clone {} {}",
            clean_line(ctx.item),
            clean_line(ctx.rid)
        );
    }
    if any(&["Host key verification failed"]) {
        return format!(
            "ssh does not know the key of {host} yet; connect once with: ssh git@{host}"
        );
    }
    if any(&[
        "Repository not found",
        "does not appear to be a git repository",
    ]) || lines
        .iter()
        .any(|line| line.contains("repository '") && line.contains("' not found"))
    {
        return "the repository was not found, or you may not read it".to_string();
    }
    if any(&["couldn't find remote ref"])
        || lines
            .iter()
            .any(|line| line.contains("Remote branch ") && line.contains(" not found"))
    {
        return match ctx.git_ref {
            Some(git_ref) => format!(
                "the branch or tag '{}' is not in the repository",
                clean_line(git_ref)
            ),
            None => "the default branch of the repository was not found".to_string(),
        };
    }
    if lines
        .iter()
        .any(|line| line.contains("transport '") && line.contains("' not allowed"))
    {
        return "git refused the address: only https, http and ssh are allowed".to_string();
    }
    if any(&[
        "Could not resolve host",
        "Connection timed out",
        "Connection refused",
        "unable to access",
    ]) {
        return format!("could not reach {host}");
    }
    if any(&["No space left on device"]) {
        return "the disk is full".to_string();
    }
    let first = lines.len().saturating_sub(limits::GIT_MESSAGE_LINES);
    let said = lines[first..].join("; ");
    let head = match code {
        Some(code) => format!("git failed (exit {code})"),
        None => "git failed (a signal ended it)".to_string(),
    };
    if said.is_empty() {
        format!("{head}: it printed no message")
    } else {
        format!("{head}: {said}")
    }
}

/// Reads the output of C0 (`git version X.Y…`) and refuses a git older than 2.30.
pub fn check_version(stdout: &[u8]) -> Result<(u32, u32), GitFailure> {
    let text = String::from_utf8_lossy(stdout);
    let first = text.lines().next().unwrap_or("");
    let unreadable = || GitFailure::Git("could not read the version of git".to_string());
    let rest = first.strip_prefix("git version ").ok_or_else(unreadable)?;
    let mut parts = rest.split('.');
    let mut number = || {
        parts.next().and_then(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<u32>().ok()
        })
    };
    let (Some(major), Some(minor)) = (number(), number()) else {
        return Err(unreadable());
    };
    if (major, minor) < (2, 30) {
        return Err(GitFailure::Git(format!(
            "git {major}.{minor} is too old; noted needs 2.30 or newer"
        )));
    }
    Ok((major, minor))
}

fn commits(n: u64) -> String {
    format!("{n} commit{}", if n == 1 { "" } else { "s" })
}

fn write_flags(flags: &CloneFlags, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if flags.tracked_changes {
        f.write_str(", tracked changes")?;
    }
    if flags.head_on_no_ref {
        f.write_str(", HEAD on no branch or tag (commits would be lost by moving)")?;
    }
    if flags.shallow {
        f.write_str(", shallow")?;
    }
    if let Some(operation) = flags.operation {
        write!(f, ", {operation} is in progress")?;
    }
    Ok(())
}

/// The sentence of a state (`repositories.md` §7.1); every stored or git-made text is cleaned.
pub(crate) fn write_state(state: &CloneState, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match state {
        CloneState::NoClone => f.write_str("no clone on this device"),
        CloneState::Broken => f.write_str(
            "the clone directory is not a git repository; move it away and run noted repo clone",
        ),
        CloneState::Elsewhere { origin, expected } => write!(
            f,
            "the clone's origin is {}; the reference says {}",
            clean_line(origin),
            clean_line(expected)
        ),
        CloneState::NoPin { flags } => {
            f.write_str("not pinned")?;
            write_flags(flags, f)?;
            f.write_str("; noted repo update pins the tip")
        }
        CloneState::AtPin {
            commit,
            branch,
            flags,
        } => {
            write!(f, "at the pin {} (", short_commit(commit))?;
            match branch {
                Some(branch) => f.write_str(&clean_line(branch))?,
                None => f.write_str("detached")?,
            }
            f.write_str(")")?;
            write_flags(flags, f)
        }
        CloneState::Behind { by, flags } => {
            write!(f, "behind the pin by {}", commits(*by))?;
            write_flags(flags, f)?;
            f.write_str(": another device pinned a newer commit; noted repo clone moves this one")
        }
        CloneState::Ahead { by, flags } => {
            write!(f, "ahead of the pin by {}", commits(*by))?;
            write_flags(flags, f)
        }
        CloneState::Diverged { head, pin, flags } => {
            write!(
                f,
                "HEAD {} is not on the line of the pin {}",
                short_commit(head),
                short_commit(pin)
            )?;
            write_flags(flags, f)
        }
        CloneState::PinMissing { pin, flags } => {
            write!(f, "the pin {} is not in this clone", short_commit(pin))?;
            write_flags(flags, f)?;
            f.write_str("; noted repo clone fetches it")
        }
    }
}
