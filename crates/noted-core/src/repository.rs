//! Repository addresses, references and pins: the pure checks, the commands shown for a clone,
//! and the names of the clone directories (`DESIGN.md` §4.2 rule 2, §5.4 "Repositories (M12)", D49).
//!
//! An address, a branch or tag and a pin are untrusted wherever they are used: they come from a
//! person, a synced store or a hand-edited file. Nothing here starts a process; the checks are
//! what stands between such a string and the command line of `git`. Whatever passes
//! [`check_address`] begins with a scheme or a host name that starts with a letter or a digit, so
//! it cannot be read as an option; the callers still put it after `--`. The refusal sentences are
//! fixed texts: none repeats the rejected value, so a hostile value cannot reach a screen through
//! an error.

use std::collections::BTreeSet;

use crate::id::{ItemId, is_short_id};
use crate::limits::{MAX_GIT_ADDRESS_BYTES, MAX_GIT_REF_BYTES};
use crate::store::Store;

/// The directory of the device state that holds the clones: `STORE/.noted/repos`.
const REPOS_DIR: &str = "repos";

/// The form of an accepted address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AddressKind {
    /// `https://HOST/PATH`.
    Https,
    /// `http://HOST/PATH`: accepted, and every front end that writes one prints [`HTTP_NOTICE`].
    Http,
    /// `ssh://[USER@]HOST[:PORT]/PATH`.
    Ssh,
    /// `[USER@]HOST:PATH`.
    ScpLike,
    /// `OWNER/REPO`, which means `https://github.com/OWNER/REPO.git`.
    GitHub,
}

/// The one line that every front end writing an `http` address prints (D49, Q50).
pub const HTTP_NOTICE: &str = "this address uses http, which is not encrypted: what is fetched can be read and changed on the way, and the pin made from it is synced; use https if the host has it";

/// What a person typed for a repository: an address and, after the first `#`, a branch or tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInput {
    /// The address, as typed and checked.
    pub address: String,
    /// The branch or tag after the first `#`, checked.
    pub git_ref: Option<String>,
}

impl RepoInput {
    /// Trims the ends of `text`, splits at the first `#` and checks both parts.
    pub fn parse(text: &str) -> Result<RepoInput, RepoError> {
        let text = text.trim();
        let (address, git_ref) = match text.split_once('#') {
            Some((address, git_ref)) => (address, Some(git_ref)),
            None => (text, None),
        };
        parse_address(address)?;
        if let Some(git_ref) = git_ref {
            check_ref(git_ref)?;
        }
        Ok(RepoInput {
            address: address.to_string(),
            git_ref: git_ref.map(str::to_string),
        })
    }
}

/// A refusal of an address, a reference or a pin: a lower-case sentence with no full stop.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RepoError(String);

impl RepoError {
    fn new(sentence: impl Into<String>) -> RepoError {
        RepoError(sentence.into())
    }
}

const WRITE_FORMS: &str =
    "https://HOST/OWNER/REPO.git, git@HOST:OWNER/REPO.git or OWNER/REPO for GitHub";

/// Checks an address against the four forms of `DESIGN.md` §4.2 rule 2 and gives its kind.
pub fn check_address(address: &str) -> Result<AddressKind, RepoError> {
    parse_address(address).map(|parsed| parsed.kind)
}

/// Checks a branch or tag name: stricter than `git check-ref-format --branch`, never looser.
pub fn check_ref(git_ref: &str) -> Result<(), RepoError> {
    if git_ref.is_empty() {
        return Err(RepoError::new(
            "the branch or tag is empty; write a branch or tag name",
        ));
    }
    if git_ref.len() > MAX_GIT_REF_BYTES {
        return Err(RepoError::new(format!(
            "the branch or tag name is longer than {MAX_GIT_REF_BYTES} bytes; write a shorter name"
        )));
    }
    if git_ref.starts_with('-') {
        return Err(RepoError::new(
            "a branch or tag name cannot start with -, which git would read as an option; write the name",
        ));
    }
    if git_ref.starts_with("refs/") {
        return Err(RepoError::new(
            "write the branch or tag name, not the full ref",
        ));
    }
    if git_ref == "@" || git_ref == "HEAD" {
        return Err(RepoError::new(
            "a branch or tag cannot be named @ or HEAD; write the name of a branch or a tag",
        ));
    }
    if !git_ref
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'+' | b'-'))
    {
        return Err(RepoError::new(
            "a branch or tag name has only letters, digits and . _ / + -; write the name",
        ));
    }
    if git_ref.starts_with(['.', '/'])
        || git_ref.ends_with(['/', '.'])
        || git_ref.ends_with(".lock")
        || ["..", "//", "/.", ".lock/"]
            .iter()
            .any(|part| git_ref.contains(part))
    {
        return Err(RepoError::new(
            "a branch or tag name cannot start with . or /, end with /, . or .lock, or hold .., //, /. or .lock/; write the name",
        ));
    }
    if matches!(git_ref.len(), 40 | 64) && git_ref.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(RepoError::new(
            "a commit id is a pin, not a reference; write a branch or tag name",
        ));
    }
    Ok(())
}

/// Checks a pin: exactly 40 or 64 lower-case hexadecimal digits.
pub fn check_pin(pin: &str) -> Result<(), RepoError> {
    if matches!(pin.len(), 40 | 64) && pin.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        Ok(())
    } else {
        Err(RepoError::new(
            "a pin is a commit id of 40 or 64 lower-case hexadecimal digits",
        ))
    }
}

/// The stored parts of a repository resource, as read: nothing here is known to be valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Repository<'a> {
    /// The address as stored.
    pub address: &'a str,
    /// The branch or tag as stored.
    pub git_ref: Option<&'a str>,
    /// The pinned commit as stored.
    pub pin: Option<&'a str>,
}

impl Repository<'_> {
    /// The kind of the address; the first failing part (address, reference, pin) is the error.
    pub fn kind(&self) -> Result<AddressKind, RepoError> {
        self.checked().map(|parsed| parsed.kind)
    }

    /// What `git` receives: the address as stored, or `https://github.com/OWNER/REPO.git` for `OWNER/REPO`.
    pub fn clone_address(&self) -> Option<String> {
        let parsed = self.checked().ok()?;
        Some(match parsed.kind {
            AddressKind::GitHub => {
                let (owner, _) = self.address.split_once('/')?;
                format!("https://github.com/{owner}/{}.git", parsed.path)
            }
            _ => self.address.to_string(),
        })
    }

    /// The host of the address, for a title when there is none (`github.com` for `OWNER/REPO`).
    pub fn host(&self) -> Option<&str> {
        self.checked().ok().map(|parsed| parsed.host)
    }

    /// The command `noted repo clone 'ITEM' 'RID'`; `None` when a stored part or `rid` fails its check.
    pub fn clone_command(&self, item: &ItemId, rid: &str) -> Option<String> {
        self.checked().ok()?;
        if !is_short_id(rid) {
            return None;
        }
        Some(format!(
            "noted repo clone {} {}",
            shell_quote(&item.to_string()),
            shell_quote(rid)
        ))
    }

    /// The plain `git` commands for a person who has no `noted`; `None` when a stored part fails its check.
    pub fn git_command(&self) -> Option<String> {
        let parsed = self.checked().ok()?;
        let address = self.clone_address()?;
        let dir = shell_quote(dir_name(parsed.path));
        let mut command = String::from("git clone");
        if let Some(git_ref) = self.git_ref {
            command.push_str(" --branch=");
            command.push_str(&shell_quote(git_ref));
        }
        command.push_str(" -- ");
        command.push_str(&shell_quote(&address));
        command.push(' ');
        command.push_str(&dir);
        if let Some(pin) = self.pin {
            command.push_str(" && git -C ");
            command.push_str(&dir);
            command.push_str(" switch --detach -- ");
            command.push_str(&shell_quote(pin));
        }
        Some(command)
    }

    fn checked(&self) -> Result<Parsed<'_>, RepoError> {
        let parsed = parse_address(self.address)?;
        if let Some(git_ref) = self.git_ref {
            check_ref(git_ref)?;
        }
        if let Some(pin) = self.pin {
            check_pin(pin)?;
        }
        Ok(parsed)
    }
}

/// Writes `value` in single quotes, an inner `'` as `'\''`: POSIX quoting, read alike by sh, bash, zsh and fish.
pub fn shell_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for c in value.chars() {
        if c == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

/// The name of a clone's directory, `ITEMID-RID`; `None` unless `rid` is a short id.
pub fn clone_dir_name(item: &ItemId, rid: &str) -> Option<String> {
    is_short_id(rid).then(|| format!("{item}-{rid}"))
}

/// Every name under `STORE/.noted/repos`, with one directory read; a missing directory is no names.
///
/// The names include a `.new-ITEMID-RID` that an interrupted clone left; a caller looks for the
/// exact [`clone_dir_name`] it wants.
pub fn clone_dirs(store: &Store) -> BTreeSet<String> {
    let Ok(entries) = std::fs::read_dir(store.state_dir().join(REPOS_DIR)) else {
        return BTreeSet::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// An address that passed: its kind, the host, and the part after the host (the repository's path).
struct Parsed<'a> {
    kind: AddressKind,
    host: &'a str,
    path: &'a str,
}

fn parse_address(address: &str) -> Result<Parsed<'_>, RepoError> {
    if address.is_empty() {
        return Err(RepoError::new(format!(
            "the address is empty; write {WRITE_FORMS}"
        )));
    }
    if address.len() > MAX_GIT_ADDRESS_BYTES {
        return Err(RepoError::new(format!(
            "the address is longer than {MAX_GIT_ADDRESS_BYTES} bytes; write a shorter one"
        )));
    }
    if address.starts_with('-') {
        return Err(RepoError::new(
            "an address cannot start with -, which git would read as an option; write https://HOST/OWNER/REPO.git",
        ));
    }
    if has_helper_prefix(address) {
        return Err(RepoError::new(format!(
            "an address that starts with a name and :: runs a helper program of git; write {WRITE_FORMS}"
        )));
    }
    if looks_like_path(address) {
        return Err(RepoError::new(
            "a path is not the same on another device; write the address of the repository, https://HOST/OWNER/REPO.git or git@HOST:OWNER/REPO.git",
        ));
    }
    let url = scheme_and_rest(address);
    if let Some((scheme, _)) = url {
        refuse_scheme(scheme)?;
    }
    if address
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\'' | '"' | '`'))
    {
        return Err(RepoError::new(
            "an address cannot hold a space, a control character or a quote",
        ));
    }
    if address.contains('\\') {
        return Err(RepoError::new(
            "an address cannot hold a backslash; write a forward slash /",
        ));
    }
    if !address.is_ascii() {
        return Err(RepoError::new(
            "an address is ASCII only; write a host name with other letters in punycode (xn--) and other characters with %",
        ));
    }
    if address.contains(['?', '#']) {
        return Err(RepoError::new(
            "an address cannot hold ? or #; write the branch or tag in its own field or after the address as #BRANCH",
        ));
    }
    match url {
        Some(("https", rest)) => parse_http(AddressKind::Https, rest),
        Some(("http", rest)) => parse_http(AddressKind::Http, rest),
        Some((_, rest)) => parse_ssh(rest),
        None => match address.split_once(':') {
            Some((left, path)) => parse_scp(left, path),
            None => parse_github(address),
        },
    }
}

/// The text before the first `::` when it could name a remote helper (`ext::sh -c …`).
fn has_helper_prefix(address: &str) -> bool {
    let end = address
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
        .unwrap_or(address.len());
    end > 0 && address[end..].starts_with("::")
}

/// A path of this device: `/x`, `./x`, `../x`, `~/x`, `\x`, `C:\x` and `C:/x`.
fn looks_like_path(address: &str) -> bool {
    let bytes = address.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    drive
        || address == "."
        || address == ".."
        || address.starts_with(['/', '\\', '~'])
        || [".", ".."].iter().any(|dots| {
            address
                .strip_prefix(dots)
                .is_some_and(|r| r.starts_with(['/', '\\']))
        })
}

/// `SCHEME://REST` when the text before the first `://` is shaped like a scheme.
fn scheme_and_rest(address: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = address.split_once("://")?;
    let mut chars = scheme.chars();
    let shaped = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    shaped.then_some((scheme, rest))
}

fn refuse_scheme(scheme: &str) -> Result<(), RepoError> {
    let sentence = match scheme {
        "https" | "http" | "ssh" => return Ok(()),
        s if s.eq_ignore_ascii_case("git") => {
            "the git protocol is not encrypted; write https://HOST/OWNER/REPO.git or git@HOST:OWNER/REPO.git"
        }
        s if s.eq_ignore_ascii_case("file") => {
            "a path is not the same on another device; write the address of the repository, https://HOST/OWNER/REPO.git or git@HOST:OWNER/REPO.git"
        }
        s if s.eq_ignore_ascii_case("ftp") || s.eq_ignore_ascii_case("ftps") => {
            "ftp is not supported; write https://HOST/OWNER/REPO.git or git@HOST:OWNER/REPO.git"
        }
        s if s.eq_ignore_ascii_case("git+ssh") || s.eq_ignore_ascii_case("ssh+git") => {
            "git+ssh:// is not supported; write ssh://HOST/OWNER/REPO.git"
        }
        _ => {
            "this kind of address is not supported; write https://, http:// or ssh:// in lower case, or git@HOST:OWNER/REPO.git"
        }
    };
    Err(RepoError::new(sentence))
}

fn parse_http(kind: AddressKind, rest: &str) -> Result<Parsed<'_>, RepoError> {
    let (authority, path) = split_authority(rest);
    if authority.contains('@') {
        return Err(RepoError::new(
            "the address has a user name or password; git asks for credentials itself",
        ));
    }
    let host = check_host_port(authority)?;
    check_url_path(path)?;
    Ok(Parsed { kind, host, path })
}

fn parse_ssh(rest: &str) -> Result<Parsed<'_>, RepoError> {
    let (authority, path) = split_authority(rest);
    let host_port = match authority.split_once('@') {
        Some((user, host_port)) => {
            if user.contains(':') {
                return Err(RepoError::new(
                    "the address has a password; git asks for credentials itself",
                ));
            }
            check_user(user)?;
            host_port
        }
        None => authority,
    };
    let host = check_host_port(host_port)?;
    check_url_path(path)?;
    Ok(Parsed {
        kind: AddressKind::Ssh,
        host,
        path,
    })
}

fn parse_scp<'a>(left: &'a str, path: &'a str) -> Result<Parsed<'a>, RepoError> {
    if left.contains('/') {
        return Err(RepoError::new(
            "a path is not the same on another device; write the address of the repository, https://HOST/OWNER/REPO.git or git@HOST:OWNER/REPO.git",
        ));
    }
    let host = match left.split_once('@') {
        Some((user, host)) => {
            check_user(user)?;
            host
        }
        None => left,
    };
    check_brackets(host)?;
    check_host(host)?;
    if path.is_empty() {
        return Err(no_path());
    }
    if path.starts_with('-') {
        return Err(RepoError::new(
            "the path of an scp-style address cannot start with -, which the remote side might read as an option; write ssh://HOST/PATH",
        ));
    }
    check_path_chars(path)?;
    if path.contains("..") {
        return Err(dotdot());
    }
    Ok(Parsed {
        kind: AddressKind::ScpLike,
        host,
        path,
    })
}

fn parse_github(address: &str) -> Result<Parsed<'_>, RepoError> {
    let mut parts = address.split('/');
    let (Some(owner), Some(repo), rest) = (parts.next(), parts.next(), parts.next()) else {
        return Err(RepoError::new(format!(
            "this is not an address; write {WRITE_FORMS}"
        )));
    };
    if rest.is_some() {
        return Err(RepoError::new(
            "write the full address for a host other than GitHub",
        ));
    }
    let owner_ok = (1..=39).contains(&owner.len())
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && owner.starts_with(|c: char| c.is_ascii_alphanumeric())
        && owner.ends_with(|c: char| c.is_ascii_alphanumeric());
    if !owner_ok {
        return Err(RepoError::new(
            "the owner of a GitHub address has letters, digits and - only, starts and ends with a letter or a digit and has at most 39 characters; write OWNER/REPO",
        ));
    }
    let repo_ok = (1..=100).contains(&repo.len())
        && repo.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !repo_ok {
        return Err(RepoError::new(
            "the repository of a GitHub address starts with a letter, a digit or _, then has letters, digits, . _ and - only, and has at most 100 characters; write OWNER/REPO",
        ));
    }
    Ok(Parsed {
        kind: AddressKind::GitHub,
        host: "github.com",
        path: repo.strip_suffix(".git").unwrap_or(repo),
    })
}

/// Splits `HOST[:PORT]/PATH` at the first `/`; the path keeps it.
fn split_authority(rest: &str) -> (&str, &str) {
    rest.find('/').map_or((rest, ""), |i| rest.split_at(i))
}

fn check_user(user: &str) -> Result<(), RepoError> {
    let ok = user.starts_with(|c: char| c.is_ascii_alphanumeric())
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(RepoError::new(
            "a user name has letters, digits and . _ - only and starts with a letter or a digit",
        ))
    }
}

fn check_brackets(text: &str) -> Result<(), RepoError> {
    if text.contains(['[', ']']) {
        Err(RepoError::new(
            "a host in brackets (an IPv6 address) is not supported; write a host name",
        ))
    } else {
        Ok(())
    }
}

/// Checks `HOST[:PORT]` and gives the host.
fn check_host_port(authority: &str) -> Result<&str, RepoError> {
    check_brackets(authority)?;
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    check_host(host)?;
    if let Some(port) = port {
        let ok = !port.is_empty()
            && port.len() <= 5
            && port.bytes().all(|b| b.is_ascii_digit())
            && matches!(port.parse::<u32>(), Ok(1..=65535));
        if !ok {
            return Err(RepoError::new("the port is a number from 1 to 65535"));
        }
    }
    Ok(host)
}

fn check_host(host: &str) -> Result<(), RepoError> {
    let Some(first) = host.bytes().next() else {
        return Err(RepoError::new(
            "the address has no host; write https://HOST/OWNER/REPO.git",
        ));
    };
    if matches!(first, b'-' | b'.') {
        return Err(RepoError::new(
            "a host name starts with a letter or a digit, never with - or a dot; write the host name",
        ));
    }
    let ok = host.len() <= 253
        && first.is_ascii_alphanumeric()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && host.ends_with(|c: char| c.is_ascii_alphanumeric());
    if ok {
        Ok(())
    } else {
        Err(RepoError::new(
            "a host name has letters, digits, . and - only, starts and ends with a letter or a digit and has at most 253 characters; write the host name",
        ))
    }
}

fn no_path() -> RepoError {
    RepoError::new("the address has no path to a repository; write https://HOST/OWNER/REPO.git")
}

fn dotdot() -> RepoError {
    RepoError::new(
        "the path of an address cannot hold .., also written %2e; write the path without it",
    )
}

fn check_path_chars(path: &str) -> Result<(), RepoError> {
    let ok = path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._~/%+@-".contains(&b));
    if ok {
        Ok(())
    } else {
        Err(RepoError::new(
            "the path of an address has letters, digits and . _ ~ / % + @ - only; write the path with these characters",
        ))
    }
}

/// The path of an `http`, `https` or `ssh` address: it starts with `/`; an escape is read.
fn check_url_path(path: &str) -> Result<(), RepoError> {
    if path.is_empty() {
        return Err(no_path());
    }
    check_path_chars(path)?;
    let bytes = path.as_bytes();
    let mut i = 0;
    while let Some(offset) = bytes[i..].iter().position(|&b| b == b'%') {
        let at = i + offset;
        let digits = bytes
            .get(at + 1..at + 3)
            .filter(|pair| pair.iter().all(u8::is_ascii_hexdigit))
            .and_then(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok());
        match digits {
            None => {
                return Err(RepoError::new(
                    "a % in an address must be followed by two hexadecimal digits",
                ));
            }
            Some(value) if value < 0x20 || value == 0x7f => {
                return Err(RepoError::new(
                    "an address cannot hold an escaped control character (%00 to %1F, %7F)",
                ));
            }
            Some(_) => {}
        }
        i = at + 3;
    }
    let decoded_dots = |segment: &str| segment.replace("%2e", ".").replace("%2E", ".") == "..";
    if path.split('/').any(decoded_dots) {
        return Err(dotdot());
    }
    Ok(())
}

/// The name of the directory a `git clone` of this path makes: the last segment without `.git`, else `repo`.
fn dir_name(path: &str) -> &str {
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let stem = last.strip_suffix(".git").unwrap_or(last);
    if stem.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
        stem
    } else {
        "repo"
    }
}
