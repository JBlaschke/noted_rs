//! WP-172a: the pure part of repositories (`DESIGN.md` §4.2 rule 2, §5.4 "Repositories (M12)", D49).
//!
//! Every accepted form and every refusal of `repository.rs` with its sentence, the commands that
//! are shown for a clone (read back through `sh`), the names of the clone directories, and a
//! cross-check of `check_ref` against a real `git`. Nothing here uses the network: a repository
//! host is `example.org`, a token or a commit id is an obviously fake value.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use noted_core::id::ItemId;
use noted_core::limits;
use noted_core::repository::{
    AddressKind, HTTP_NOTICE, RepoInput, Repository, check_address, check_pin, check_ref,
    clone_dir_name, clone_dirs, shell_quote,
};
use noted_core::store::Store;
use proptest::prelude::*;

const ITEM: &str = "01JF3Z8K4T9XQ2M7N5P6R8S0VW";
const PIN40: &str = "4f0b6a5c1d2e3f40516273849a0b1c2d3e4f5a6b";
const PIN64: &str = "4f0b6a5c1d2e3f40516273849a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b";

const FORMS: &str = "https://HOST/OWNER/REPO.git, git@HOST:OWNER/REPO.git or OWNER/REPO for GitHub";
const EMPTY: &str = "the address is empty; write https://HOST/OWNER/REPO.git, git@HOST:OWNER/REPO.git or OWNER/REPO for GitHub";
const LEADING_DASH: &str = "an address cannot start with -, which git would read as an option; write https://HOST/OWNER/REPO.git";
const HELPER: &str = "an address that starts with a name and :: runs a helper program of git; write https://HOST/OWNER/REPO.git, git@HOST:OWNER/REPO.git or OWNER/REPO for GitHub";
const PATH: &str = "a path is not the same on another device; write the address of the repository, https://HOST/OWNER/REPO.git or git@HOST:OWNER/REPO.git";
const GIT_PROTOCOL: &str = "the git protocol is not encrypted; write https://HOST/OWNER/REPO.git or git@HOST:OWNER/REPO.git";
const FTP: &str =
    "ftp is not supported; write https://HOST/OWNER/REPO.git or git@HOST:OWNER/REPO.git";
const GIT_SSH: &str = "git+ssh:// is not supported; write ssh://HOST/OWNER/REPO.git";
const OTHER_SCHEME: &str = "this kind of address is not supported; write https://, http:// or ssh:// in lower case, or git@HOST:OWNER/REPO.git";
const CONTROL: &str = "an address cannot hold a space, a control character or a quote";
const BACKSLASH: &str = "an address cannot hold a backslash; write a forward slash /";
const NON_ASCII: &str = "an address is ASCII only; write a host name with other letters in punycode (xn--) and other characters with %";
const QUERY: &str = "an address cannot hold ? or #; write the branch or tag in its own field or after the address as #BRANCH";
const CREDS: &str = "the address has a user name or password; git asks for credentials itself";
const PASSWORD: &str = "the address has a password; git asks for credentials itself";
const USER: &str =
    "a user name has letters, digits and . _ - only and starts with a letter or a digit";
const IPV6: &str = "a host in brackets (an IPv6 address) is not supported; write a host name";
const NO_HOST: &str = "the address has no host; write https://HOST/OWNER/REPO.git";
const HOST_START: &str =
    "a host name starts with a letter or a digit, never with - or a dot; write the host name";
const HOST_CHARS: &str = "a host name has letters, digits, . and - only, starts and ends with a letter or a digit and has at most 253 characters; write the host name";
const PORT: &str = "the port is a number from 1 to 65535";
const NO_PATH: &str = "the address has no path to a repository; write https://HOST/OWNER/REPO.git";
const PATH_CHARS: &str = "the path of an address has letters, digits and . _ ~ / % + @ - only; write the path with these characters";
const DOTDOT: &str =
    "the path of an address cannot hold .., also written %2e; write the path without it";
const PERCENT: &str = "a % in an address must be followed by two hexadecimal digits";
const ESCAPED_CONTROL: &str =
    "an address cannot hold an escaped control character (%00 to %1F, %7F)";
const SCP_DASH: &str = "the path of an scp-style address cannot start with -, which the remote side might read as an option; write ssh://HOST/PATH";
const NOT_AN_ADDRESS: &str = "this is not an address; write https://HOST/OWNER/REPO.git, git@HOST:OWNER/REPO.git or OWNER/REPO for GitHub";
const OTHER_HOST: &str = "write the full address for a host other than GitHub";
const GITHUB_OWNER: &str = "the owner of a GitHub address has letters, digits and - only, starts and ends with a letter or a digit and has at most 39 characters; write OWNER/REPO";
const GITHUB_REPO: &str = "the repository of a GitHub address starts with a letter, a digit or _, then has letters, digits, . _ and - only, and has at most 100 characters; write OWNER/REPO";

const REF_EMPTY: &str = "the branch or tag is empty; write a branch or tag name";
const REF_DASH: &str =
    "a branch or tag name cannot start with -, which git would read as an option; write the name";
const REF_FULL: &str = "write the branch or tag name, not the full ref";
const REF_CHARS: &str =
    "a branch or tag name has only letters, digits and . _ / + -; write the name";
const REF_AT_HEAD: &str =
    "a branch or tag cannot be named @ or HEAD; write the name of a branch or a tag";
const REF_SHAPE: &str = "a branch or tag name cannot start with . or /, end with /, . or .lock, or hold .., //, /. or .lock/; write the name";
const REF_COMMIT: &str = "a commit id is a pin, not a reference; write a branch or tag name";
const PIN_SENTENCE: &str = "a pin is a commit id of 40 or 64 lower-case hexadecimal digits";

fn item() -> ItemId {
    ITEM.parse().unwrap()
}

fn sentence(result: Result<impl std::fmt::Debug, noted_core::repository::RepoError>) -> String {
    result.unwrap_err().to_string()
}

fn assert_shape(sentence: &str) {
    assert!(!sentence.is_empty());
    assert!(
        sentence.bytes().all(|b| (0x20..=0x7e).contains(&b)),
        "not one printable ASCII line: {sentence:?}"
    );
    assert!(
        sentence.starts_with(|c: char| c.is_ascii_lowercase()),
        "does not start with a lower-case letter: {sentence:?}"
    );
    assert!(
        !sentence.ends_with('.'),
        "ends with a full stop: {sentence:?}"
    );
}

fn assert_refused(table: &[(&str, &str)]) {
    for (address, expected) in table {
        let got = sentence(check_address(address));
        assert_eq!(&got, expected, "address {address:?}");
        assert_shape(&got);
        if address.len() >= 9 {
            assert!(
                !got.contains(address),
                "the sentence repeats the address {address:?}: {got:?}"
            );
        }
    }
}

fn assert_accepted(table: &[(&str, AddressKind)]) {
    for (address, kind) in table {
        assert_eq!(
            check_address(address).as_ref().ok(),
            Some(kind),
            "address {address:?}"
        );
        let repository = Repository {
            address,
            git_ref: None,
            pin: None,
        };
        assert_eq!(repository.kind().ok(), Some(*kind), "address {address:?}");
    }
}

#[test]
fn the_eleven_constants_have_the_contract_values() {
    assert_eq!(limits::MAX_GIT_ADDRESS_BYTES, 512);
    assert_eq!(limits::MAX_GIT_REF_BYTES, 200);
    assert_eq!(limits::GIT_CLONE_TIMEOUT, Duration::from_secs(30 * 60));
    assert_eq!(limits::GIT_FETCH_TIMEOUT, Duration::from_secs(10 * 60));
    assert_eq!(limits::GIT_LOCAL_TIMEOUT, Duration::from_secs(30));
    assert_eq!(limits::GIT_STOP_GRACE, Duration::from_secs(3));
    assert_eq!(limits::GIT_POLL, Duration::from_millis(100));
    assert_eq!(limits::GIT_MAX_OUTPUT_BYTES, 256 * 1024);
    assert_eq!(limits::GIT_MESSAGE_LINES, 12);
    assert_eq!(limits::CLONE_MAX_BYTES, 2 * 1024 * 1024 * 1024);
    assert_eq!(limits::CLONE_MIN_FREE_BYTES, 512 * 1024 * 1024);
}

#[test]
fn https_and_http_addresses_are_accepted() {
    assert_accepted(&[
        ("https://example.org/team/repo.git", AddressKind::Https),
        ("https://example.org/team/repo", AddressKind::Https),
        ("https://example.org/", AddressKind::Https),
        ("https://example.org:8443/team/repo.git", AddressKind::Https),
        ("https://example.org:1/x", AddressKind::Https),
        ("https://example.org:65535/x", AddressKind::Https),
        ("https://a/x", AddressKind::Https),
        (
            "https://git-host.example.org/~team/re_po+x@y/a%20b.git",
            AddressKind::Https,
        ),
        ("https://example.org/a..b/c", AddressKind::Https),
        ("https://example.org/.hidden/repo.git", AddressKind::Https),
        ("http://example.org/team/repo.git", AddressKind::Http),
        ("http://example.org:8080/team/repo.git", AddressKind::Http),
        ("http://127.0.0.1:3000/team/repo.git", AddressKind::Http),
    ]);
}

#[test]
fn ssh_addresses_are_accepted() {
    assert_accepted(&[
        ("ssh://example.org/team/repo.git", AddressKind::Ssh),
        ("ssh://git@example.org/team/repo.git", AddressKind::Ssh),
        ("ssh://git@example.org:2222/team/repo.git", AddressKind::Ssh),
        ("ssh://example.org:22/team/repo.git", AddressKind::Ssh),
        ("ssh://a.b_c-d@example.org/~team/repo", AddressKind::Ssh),
        ("ssh://9user@example.org/x", AddressKind::Ssh),
    ]);
}

#[test]
fn scp_like_addresses_are_accepted() {
    assert_accepted(&[
        ("git@example.org:team/repo.git", AddressKind::ScpLike),
        ("example.org:team/repo.git", AddressKind::ScpLike),
        ("example.org:/srv/git/repo.git", AddressKind::ScpLike),
        ("deploy.user@example.org:team/repo", AddressKind::ScpLike),
        ("git@example.org:~team/repo.git", AddressKind::ScpLike),
        ("git@example.org:a.b/c", AddressKind::ScpLike),
        ("git@example.org:repo", AddressKind::ScpLike),
        ("c:repo", AddressKind::ScpLike),
    ]);
}

#[test]
fn github_shorthand_is_accepted() {
    assert_accepted(&[
        ("team/repo", AddressKind::GitHub),
        ("team/repo.git", AddressKind::GitHub),
        ("Team-1/Re_po.x-y", AddressKind::GitHub),
        ("a/b", AddressKind::GitHub),
        ("a/_b", AddressKind::GitHub),
        ("9/9", AddressKind::GitHub),
        (
            &format!("{}/{}", "o".repeat(39), "r".repeat(100)),
            AddressKind::GitHub,
        ),
    ]);
}

#[test]
fn the_longest_address_is_512_bytes() {
    let at_limit = format!("https://example.org/{}", "a".repeat(512 - 20));
    assert_eq!(at_limit.len(), limits::MAX_GIT_ADDRESS_BYTES);
    assert_eq!(check_address(&at_limit).ok(), Some(AddressKind::Https));
    let over = format!("{at_limit}a");
    assert_refused(&[(
        &over,
        "the address is longer than 512 bytes; write a shorter one",
    )]);
    let way_over = format!("-{}", "a".repeat(10_000));
    assert_refused(&[(
        &way_over,
        "the address is longer than 512 bytes; write a shorter one",
    )]);
}

#[test]
fn an_empty_address_and_a_bare_word_are_refused() {
    assert_refused(&[
        ("", EMPTY),
        ("repo", NOT_AN_ADDRESS),
        ("example.org", NOT_AN_ADDRESS),
        ("localhost", NOT_AN_ADDRESS),
    ]);
    assert_eq!(EMPTY, format!("the address is empty; write {FORMS}"));
}

#[test]
fn an_address_that_starts_with_a_dash_is_refused() {
    assert_refused(&[
        ("-", LEADING_DASH),
        ("-x", LEADING_DASH),
        ("--upload-pack=touch x", LEADING_DASH),
        ("--upload-pack=touch${IFS}x", LEADING_DASH),
        ("--upload-pack=/bin/true", LEADING_DASH),
        ("-oProxyCommand=touch x:path", LEADING_DASH),
        ("-oProxyCommand=x:path", LEADING_DASH),
        ("--help", LEADING_DASH),
        ("--config=core.sshCommand=x", LEADING_DASH),
        ("-u", LEADING_DASH),
        ("-https://example.org/x", LEADING_DASH),
        ("-\u{e9}", LEADING_DASH),
    ]);
}

#[test]
fn a_helper_prefix_is_refused() {
    assert_refused(&[
        ("ext::sh -c touch% x", HELPER),
        ("ext::sh", HELPER),
        ("fd::17/foo", HELPER),
        ("transport::address", HELPER),
        ("a::b", HELPER),
        ("ssh::host/path", HELPER),
        ("https::example.org/x", HELPER),
        ("git+ssh::x", HELPER),
        ("EXT::sh -c x", HELPER),
        ("ext::", HELPER),
    ]);
}

#[test]
fn a_path_is_refused() {
    assert_refused(&[
        ("/tmp/repo", PATH),
        ("/", PATH),
        ("//host/share", PATH),
        ("./repo", PATH),
        ("../repo", PATH),
        (".", PATH),
        ("..", PATH),
        ("~/repo", PATH),
        ("~team/repo", PATH),
        ("~", PATH),
        ("\\\\host\\share", PATH),
        ("\\repo", PATH),
        (".\\repo", PATH),
        ("..\\repo", PATH),
        ("C:\\repo", PATH),
        ("c:/repo", PATH),
        ("Z:\\a\\b", PATH),
        ("file:///tmp/repo", PATH),
        ("file://localhost/tmp/repo", PATH),
        ("FILE:///tmp/repo", PATH),
        ("team/repo:x", PATH),
        ("./team:repo", PATH),
    ]);
}

#[test]
fn the_other_schemes_are_refused() {
    assert_refused(&[
        ("git://example.org/team/repo.git", GIT_PROTOCOL),
        ("GIT://example.org/team/repo.git", GIT_PROTOCOL),
        ("ftp://example.org/team/repo.git", FTP),
        ("ftps://example.org/team/repo.git", FTP),
        ("git+ssh://git@example.org/team/repo.git", GIT_SSH),
        ("ssh+git://git@example.org/team/repo.git", GIT_SSH),
        ("HTTPS://example.org/team/repo.git", OTHER_SCHEME),
        ("Http://example.org/team/repo.git", OTHER_SCHEME),
        ("SSH://example.org/team/repo.git", OTHER_SCHEME),
        ("svn://example.org/team/repo", OTHER_SCHEME),
        ("rsync://example.org/team/repo", OTHER_SCHEME),
        ("ext://example.org/x", OTHER_SCHEME),
        ("javascript://example.org/x", OTHER_SCHEME),
        ("x-y.z+w://example.org/x", OTHER_SCHEME),
        ("data://x", OTHER_SCHEME),
    ]);
}

#[test]
fn a_space_a_control_character_or_a_quote_is_refused() {
    assert_refused(&[
        ("https://example.org/a b", CONTROL),
        (" https://example.org/x", CONTROL),
        ("https://example.org/x ", CONTROL),
        ("https://example.org/a\nb", CONTROL),
        ("https://example.org/a\rb", CONTROL),
        ("https://example.org/a\tb", CONTROL),
        ("https://example.org/a\0b", CONTROL),
        ("https://example.org/a\u{7f}b", CONTROL),
        ("https://example.org/a\u{1b}[31mb", CONTROL),
        ("https://example.org/a\u{85}b", CONTROL),
        ("https://example.org/a\u{2028}b", CONTROL),
        ("https://example.org/a\u{a0}b", CONTROL),
        ("https://example.org/a'b", CONTROL),
        ("https://example.org/a\"b", CONTROL),
        ("https://example.org/a`b", CONTROL),
        ("git@example.org:team/re po", CONTROL),
        ("git@example.org:team/repo\n", CONTROL),
        ("git@example.org:'team'/repo", CONTROL),
        ("team/re\npo", CONTROL),
        ("ssh://git@example.org/a b", CONTROL),
    ]);
}

#[test]
fn a_backslash_is_refused() {
    assert_refused(&[
        ("https://example.org\\team\\repo", BACKSLASH),
        ("https://example.org/team\\repo", BACKSLASH),
        ("git@example.org:team\\repo", BACKSLASH),
        ("ssh://git@example.org/team\\repo", BACKSLASH),
        ("team\\repo", BACKSLASH),
    ]);
}

#[test]
fn non_ascii_is_refused() {
    assert_refused(&[
        ("https://ex\u{e4}mple.org/team/repo", NON_ASCII),
        ("https://example.org/t\u{eb}am/repo", NON_ASCII),
        ("https://example.org/\u{1f980}", NON_ASCII),
        ("git@ex\u{e4}mple.org:team/repo", NON_ASCII),
        ("git@example.org:t\u{eb}am/repo", NON_ASCII),
        ("ssh://git@ex\u{e4}mple.org/team/repo", NON_ASCII),
        ("\u{e9}team/repo", NON_ASCII),
        ("https://example.org/\u{ff0f}x", NON_ASCII),
        ("https://\u{430}pple.example.org/x", NON_ASCII),
    ]);
}

#[test]
fn a_query_or_a_fragment_is_refused() {
    assert_refused(&[
        ("https://example.org/team/repo?x=1", QUERY),
        ("https://example.org/team/repo#main", QUERY),
        ("https://example.org/team/repo.git?service=x#y", QUERY),
        ("git@example.org:team/repo#main", QUERY),
        ("ssh://git@example.org/team/repo?x", QUERY),
        ("team/repo#main", QUERY),
        ("team/repo?", QUERY),
    ]);
}

#[test]
fn a_user_name_or_a_password_is_refused() {
    assert_refused(&[
        ("https://user@example.org/team/repo.git", CREDS),
        ("https://user:secret@example.org/team/repo.git", CREDS),
        ("http://user@example.org/team/repo.git", CREDS),
        ("http://user:secret@example.org:8080/team/repo.git", CREDS),
        ("https://@example.org/team/repo.git", CREDS),
        ("https://example.org:80@other.example.net/x", CREDS),
        ("https://example.org@other.example.net/x", CREDS),
        ("https://a@b@example.org/x", CREDS),
        ("ssh://git:secret@example.org/team/repo.git", PASSWORD),
        ("ssh://git:@example.org/team/repo.git", PASSWORD),
        ("ssh://:secret@example.org/team/repo.git", PASSWORD),
    ]);
    assert_eq!(
        check_address("https://example.org/team/@user/repo").ok(),
        Some(AddressKind::Https)
    );
}

#[test]
fn a_bad_user_name_is_refused() {
    assert_refused(&[
        ("ssh://@example.org/x", USER),
        ("ssh://-x@example.org/x", USER),
        ("ssh://.x@example.org/x", USER),
        ("ssh://_x@example.org/x", USER),
        ("ssh://us!er@example.org/x", USER),
        ("ssh://us%65r@example.org/x", USER),
        ("ssh://us$er@example.org/x", USER),
        ("@example.org:team/repo", USER),
        (".git@example.org:team/repo", USER),
        ("-git@example.org:team/repo", LEADING_DASH),
        ("gi;t@example.org:team/repo", USER),
        ("gi(t)@example.org:team/repo", USER),
    ]);
}

#[test]
fn a_bracketed_host_is_refused() {
    assert_refused(&[
        ("https://[::1]/team/repo", IPV6),
        ("https://[::1]:8443/team/repo", IPV6),
        ("https://[::1/team/repo", IPV6),
        ("https://example.org]/team/repo", IPV6),
        ("ssh://git@[2001:db8::1]:22/team/repo", IPV6),
        ("ssh://[::1]/team/repo", IPV6),
        ("git@[::1]:team/repo", IPV6),
        ("[::1]:team/repo", IPV6),
        ("git@exa[mple.org:team/repo", IPV6),
    ]);
}

#[test]
fn an_address_with_no_host_is_refused() {
    assert_refused(&[
        ("https://", NO_HOST),
        ("https:///team/repo", NO_HOST),
        ("http://:80/team/repo", NO_HOST),
        ("ssh://", NO_HOST),
        ("ssh:///team/repo", NO_HOST),
        ("ssh://git@/team/repo", NO_HOST),
        (":team/repo", NO_HOST),
        ("git@:team/repo", NO_HOST),
    ]);
}

#[test]
fn a_host_that_could_be_an_option_is_refused() {
    assert_refused(&[
        ("https://-example.org/team/repo", HOST_START),
        ("https://.example.org/team/repo", HOST_START),
        ("https://-oProxyCommand=touch%20x/team/repo", HOST_START),
        ("ssh://-oProxyCommand=touch%20x/path", HOST_START),
        ("ssh://git@-oProxyCommand=touch%20x/path", HOST_START),
        ("ssh://-x:22/path", HOST_START),
        ("git@-oProxyCommand=x:path", HOST_START),
        ("-oProxyCommand=x:path", LEADING_DASH),
        ("git@.example.org:path", HOST_START),
        ("git@-example.org:team/repo", HOST_START),
        ("-example.org:team/repo", LEADING_DASH),
    ]);
}

#[test]
fn a_host_with_other_characters_is_refused() {
    let long = "a".repeat(254);
    assert_refused(&[
        ("https://exa_mple.org/x", HOST_CHARS),
        ("https://example.org./x", HOST_CHARS),
        ("https://example-/x", HOST_CHARS),
        ("https://exa=mple.org/x", HOST_CHARS),
        ("https://exa;mple.org/x", HOST_CHARS),
        ("https://exa$mple.org/x", HOST_CHARS),
        ("https://exa%2emple.org/x", HOST_CHARS),
        ("https://exa(mple.org/x", HOST_CHARS),
        ("ssh://git@exa_mple.org/x", HOST_CHARS),
        ("git@exa_mple.org:x", HOST_CHARS),
        ("git@example.org.:x", HOST_CHARS),
        (&format!("https://{long}/x"), HOST_CHARS),
        (&format!("git@{long}:x"), HOST_CHARS),
    ]);
    let longest = "a".repeat(253);
    assert_eq!(
        check_address(&format!("https://{longest}/x")).ok(),
        Some(AddressKind::Https)
    );
    assert_eq!(
        check_address("https://a..b/x").ok(),
        Some(AddressKind::Https),
        "the host grammar of the contract allows two dots"
    );
}

#[test]
fn a_port_outside_1_to_65535_is_refused() {
    assert_refused(&[
        ("https://example.org:0/x", PORT),
        ("https://example.org:65536/x", PORT),
        ("https://example.org:99999/x", PORT),
        ("https://example.org:100000/x", PORT),
        ("https://example.org:99999999999999999999/x", PORT),
        ("https://example.org:/x", PORT),
        ("https://example.org:http/x", PORT),
        ("https://example.org:-1/x", PORT),
        ("https://example.org:+80/x", PORT),
        ("https://example.org:80:80/x", PORT),
        ("https://example.org:8 0/x", CONTROL),
        ("ssh://git@example.org:0/x", PORT),
        ("ssh://git@example.org:abc/x", PORT),
        ("ssh://example.org:/x", PORT),
        ("http://example.org:65536/x", PORT),
    ]);
}

#[test]
fn an_address_with_no_path_is_refused() {
    assert_refused(&[
        ("https://example.org", NO_PATH),
        ("http://example.org:80", NO_PATH),
        ("ssh://example.org", NO_PATH),
        ("ssh://git@example.org:22", NO_PATH),
        ("git@example.org:", NO_PATH),
        ("example.org:", NO_PATH),
    ]);
}

#[test]
fn a_path_with_other_characters_is_refused() {
    assert_refused(&[
        ("https://example.org/a;b", PATH_CHARS),
        ("https://example.org/a$b", PATH_CHARS),
        ("https://example.org/a(b)", PATH_CHARS),
        ("https://example.org/a=b", PATH_CHARS),
        ("https://example.org/a,b", PATH_CHARS),
        ("https://example.org/a!b", PATH_CHARS),
        ("https://example.org/a:b", PATH_CHARS),
        ("https://example.org/a|b", PATH_CHARS),
        ("https://example.org/a&b", PATH_CHARS),
        ("https://example.org/a<b>", PATH_CHARS),
        ("https://example.org/a*b", PATH_CHARS),
        ("https://example.org/{a,b}", PATH_CHARS),
        ("https://example.org/a^b", PATH_CHARS),
        ("git@example.org:a;touch", PATH_CHARS),
        ("git@example.org:a|b", PATH_CHARS),
        ("git@example.org:a&b", PATH_CHARS),
        ("git@example.org:a$(x)", PATH_CHARS),
        ("git@example.org:a:b", PATH_CHARS),
        ("a:b@example.org:team/repo", PATH_CHARS),
        ("git@example.org:a*b", PATH_CHARS),
        ("git@example.org:a=b", PATH_CHARS),
        ("ssh://git@example.org/a;b", PATH_CHARS),
    ]);
}

#[test]
fn a_dot_dot_in_a_path_is_refused() {
    assert_refused(&[
        ("https://example.org/team/../x", DOTDOT),
        ("https://example.org/..", DOTDOT),
        ("https://example.org/../x", DOTDOT),
        ("https://example.org/x/..", DOTDOT),
        ("https://example.org/%2e%2e/x", DOTDOT),
        ("https://example.org/%2E%2E/x", DOTDOT),
        ("https://example.org/%2e./x", DOTDOT),
        ("https://example.org/.%2E/x", DOTDOT),
        ("http://example.org/team/%2e%2E", DOTDOT),
        ("ssh://git@example.org/../x", DOTDOT),
        ("ssh://git@example.org/team/%2e%2e/x", DOTDOT),
        ("git@example.org:../x", DOTDOT),
        ("git@example.org:team/../x", DOTDOT),
        ("git@example.org:a..b", DOTDOT),
        ("git@example.org:team/..", DOTDOT),
    ]);
}

#[test]
fn a_bad_percent_escape_is_refused() {
    assert_refused(&[
        ("https://example.org/a%", PERCENT),
        ("https://example.org/a%2", PERCENT),
        ("https://example.org/a%zz", PERCENT),
        ("https://example.org/a%2g", PERCENT),
        ("https://example.org/a%+1", PERCENT),
        ("ssh://git@example.org/a%", PERCENT),
        ("https://example.org/a%00", ESCAPED_CONTROL),
        ("https://example.org/a%0a", ESCAPED_CONTROL),
        ("https://example.org/a%0D", ESCAPED_CONTROL),
        ("https://example.org/a%1f", ESCAPED_CONTROL),
        ("https://example.org/a%7f", ESCAPED_CONTROL),
        ("ssh://git@example.org/a%0a", ESCAPED_CONTROL),
    ]);
    for ok in [
        "https://example.org/a%20b",
        "https://example.org/a%7e",
        "https://example.org/a%25b",
        "https://example.org/a%80",
        "https://example.org/a%ff",
    ] {
        assert_eq!(check_address(ok).ok(), Some(AddressKind::Https), "{ok}");
    }
}

#[test]
fn an_scp_path_that_starts_with_a_dash_is_refused() {
    assert_refused(&[
        ("git@example.org:-x/repo", SCP_DASH),
        ("example.org:-x", SCP_DASH),
        ("git@example.org:--upload-pack=x", SCP_DASH),
        ("git@example.org:-oProxyCommand=x", SCP_DASH),
    ]);
    assert_eq!(
        check_address("git@example.org:team/-x").ok(),
        Some(AddressKind::ScpLike)
    );
    assert_eq!(
        check_address("git@example.org:/-x").ok(),
        Some(AddressKind::ScpLike)
    );
}

#[test]
fn a_github_shorthand_of_the_wrong_shape_is_refused() {
    assert_refused(&[
        ("example.org/team/repo.git", OTHER_HOST),
        ("HOST/OWNER/REPO", OTHER_HOST),
        ("a/b/c", OTHER_HOST),
        ("team/repo/", OTHER_HOST),
        ("/", PATH),
        ("team/", GITHUB_REPO),
        ("/repo", PATH),
        ("example.org/repo", GITHUB_OWNER),
        ("-team/repo", LEADING_DASH),
        ("_team/repo", GITHUB_OWNER),
        ("team-/repo", GITHUB_OWNER),
        ("te_am/repo", GITHUB_OWNER),
        ("te$am/repo", GITHUB_OWNER),
        (&format!("{}/repo", "o".repeat(40)), GITHUB_OWNER),
        ("team/.git", GITHUB_REPO),
        ("team/.hidden", GITHUB_REPO),
        ("team/-repo", GITHUB_REPO),
        ("team/re$po", GITHUB_REPO),
        ("team/re%po", GITHUB_REPO),
        ("team/re po", CONTROL),
        (&format!("team/{}", "r".repeat(101)), GITHUB_REPO),
    ]);
}

#[test]
fn every_refusal_is_one_plain_lower_case_sentence() {
    let sentences = [
        EMPTY,
        LEADING_DASH,
        HELPER,
        PATH,
        GIT_PROTOCOL,
        FTP,
        GIT_SSH,
        OTHER_SCHEME,
        CONTROL,
        BACKSLASH,
        NON_ASCII,
        QUERY,
        CREDS,
        PASSWORD,
        USER,
        IPV6,
        NO_HOST,
        HOST_START,
        HOST_CHARS,
        PORT,
        NO_PATH,
        PATH_CHARS,
        DOTDOT,
        PERCENT,
        ESCAPED_CONTROL,
        SCP_DASH,
        NOT_AN_ADDRESS,
        OTHER_HOST,
        GITHUB_OWNER,
        GITHUB_REPO,
        REF_EMPTY,
        REF_DASH,
        REF_FULL,
        REF_CHARS,
        REF_AT_HEAD,
        REF_SHAPE,
        REF_COMMIT,
        PIN_SENTENCE,
    ];
    for text in sentences {
        assert_shape(text);
    }
    assert_shape(HTTP_NOTICE);
}

#[test]
fn the_http_notice_is_the_text_of_the_contract() {
    assert_eq!(
        HTTP_NOTICE,
        "this address uses http, which is not encrypted: what is fetched can be read and changed on the way, and the pin made from it is synced; use https if the host has it"
    );
    assert!(HTTP_NOTICE.bytes().all(|b| (0x20..=0x7e).contains(&b)));
    assert!(!HTTP_NOTICE.ends_with('.'));
}

#[test]
fn a_reference_with_the_allowed_characters_is_accepted() {
    for name in [
        "main",
        "master",
        "v1.2.3",
        "release/1.0",
        "feature/a_b-c+d",
        "Main",
        "UPPER",
        "a",
        "9",
        "a.b",
        "a/b/c",
        "a./b",
        "heads/main",
        "refs",
        "refs-x/y",
        "head",
        "HEADX",
        &"a".repeat(limits::MAX_GIT_REF_BYTES),
        &"a".repeat(39),
        &"a".repeat(41),
        &"g".repeat(40),
        &"a".repeat(63),
        &"a".repeat(65),
        &format!("{}-", "a".repeat(39)),
    ] {
        assert_eq!(check_ref(name), Ok(()), "ref {name:?}");
    }
}

#[test]
fn a_reference_that_git_or_noted_would_misread_is_refused() {
    let long = "a".repeat(limits::MAX_GIT_REF_BYTES + 1);
    let too_long = "the branch or tag name is longer than 200 bytes; write a shorter name";
    let table: &[(&str, &str)] = &[
        ("", REF_EMPTY),
        (&long, too_long),
        ("-", REF_DASH),
        ("-x", REF_DASH),
        ("--upload-pack=x", REF_DASH),
        ("--orphan", REF_DASH),
        ("-b", REF_DASH),
        ("refs/heads/main", REF_FULL),
        ("refs/tags/v1", REF_FULL),
        ("refs/", REF_FULL),
        ("@", REF_AT_HEAD),
        ("HEAD", REF_AT_HEAD),
        ("a b", REF_CHARS),
        (" main", REF_CHARS),
        ("main ", REF_CHARS),
        ("a:b", REF_CHARS),
        ("a~1", REF_CHARS),
        ("a^", REF_CHARS),
        ("a?b", REF_CHARS),
        ("a*b", REF_CHARS),
        ("a[b", REF_CHARS),
        ("a\\b", REF_CHARS),
        ("a@b", REF_CHARS),
        ("a@{b}", REF_CHARS),
        ("a'b", REF_CHARS),
        ("a\"b", REF_CHARS),
        ("a`b", REF_CHARS),
        ("a$b", REF_CHARS),
        ("a;b", REF_CHARS),
        ("a\nb", REF_CHARS),
        ("a\0b", REF_CHARS),
        ("a\u{7f}b", REF_CHARS),
        ("m\u{e4}in", REF_CHARS),
        ("a#b", REF_CHARS),
        ("a%b", REF_CHARS),
        (".x", REF_SHAPE),
        (".", REF_SHAPE),
        ("..", REF_SHAPE),
        ("/x", REF_SHAPE),
        ("/", REF_SHAPE),
        ("x/", REF_SHAPE),
        ("x.", REF_SHAPE),
        ("x/y.", REF_SHAPE),
        ("x.lock", REF_SHAPE),
        (".lock", REF_SHAPE),
        ("a/b.lock", REF_SHAPE),
        ("a.lock/b", REF_SHAPE),
        ("a..b", REF_SHAPE),
        ("a//b", REF_SHAPE),
        ("a/.b", REF_SHAPE),
        ("a/./b", REF_SHAPE),
        ("a/../b", REF_SHAPE),
        (PIN40, REF_COMMIT),
        (PIN64, REF_COMMIT),
        (&PIN40.to_uppercase(), REF_COMMIT),
        (&"0".repeat(40), REF_COMMIT),
        (&"F".repeat(64), REF_COMMIT),
    ];
    for (name, expected) in table {
        let got = sentence(check_ref(name));
        assert_eq!(&got, expected, "ref {name:?}");
        assert_shape(&got);
        if name.len() >= 6 {
            assert!(!got.contains(name), "the sentence repeats {name:?}");
        }
    }
}

#[test]
fn a_pin_is_40_or_64_lower_case_hex_digits() {
    assert_eq!(check_pin(PIN40), Ok(()));
    assert_eq!(check_pin(PIN64), Ok(()));
    assert_eq!(check_pin(&"0".repeat(40)), Ok(()));
    assert_eq!(check_pin(&"f".repeat(64)), Ok(()));
    for bad in [
        "",
        "main",
        "-x",
        "--upload-pack=x",
        &PIN40.to_uppercase(),
        &PIN64.to_uppercase(),
        &PIN40[..39],
        &PIN40[..7],
        &format!("{PIN40}0"),
        &PIN64[..63],
        &format!("{PIN64}0"),
        &"g".repeat(40),
        &format!("{} ", &PIN40[..39]),
        &format!("{}\n", &PIN40[..39]),
        &format!("{PIN40}\n"),
        &"\u{e9}".repeat(20),
        &"a".repeat(48),
    ] {
        let got = sentence(check_pin(bad));
        assert_eq!(got, PIN_SENTENCE, "pin {bad:?}");
        assert_shape(&got);
    }
}

#[test]
fn the_input_is_split_at_the_first_hash() {
    let parsed = RepoInput::parse("https://example.org/team/repo.git#main").unwrap();
    assert_eq!(parsed.address, "https://example.org/team/repo.git");
    assert_eq!(parsed.git_ref.as_deref(), Some("main"));

    let parsed = RepoInput::parse("team/repo#release/1.0").unwrap();
    assert_eq!(parsed.address, "team/repo");
    assert_eq!(parsed.git_ref.as_deref(), Some("release/1.0"));

    let parsed = RepoInput::parse("git@example.org:team/repo.git").unwrap();
    assert_eq!(parsed.address, "git@example.org:team/repo.git");
    assert_eq!(parsed.git_ref, None);

    assert_eq!(
        sentence(RepoInput::parse("team/repo#a#b")),
        REF_CHARS,
        "the second # belongs to the reference"
    );
    assert_eq!(sentence(RepoInput::parse("team/repo#")), REF_EMPTY);
    assert_eq!(sentence(RepoInput::parse("#main")), EMPTY);
    assert_eq!(sentence(RepoInput::parse("#")), EMPTY);
    assert_eq!(sentence(RepoInput::parse("")), EMPTY);
    assert_eq!(sentence(RepoInput::parse("  \t\n ")), EMPTY);
}

#[test]
fn the_input_is_trimmed_at_its_ends_only() {
    let parsed = RepoInput::parse("  \thttps://example.org/team/repo.git#main \n").unwrap();
    assert_eq!(parsed.address, "https://example.org/team/repo.git");
    assert_eq!(parsed.git_ref.as_deref(), Some("main"));

    assert_eq!(
        sentence(RepoInput::parse("https://example.org/a b#main")),
        CONTROL
    );
    assert_eq!(sentence(RepoInput::parse("team/repo # main")), CONTROL);
    assert_eq!(sentence(RepoInput::parse("team/repo#ma in")), REF_CHARS);
}

#[test]
fn the_input_checks_the_address_before_the_reference() {
    assert_eq!(sentence(RepoInput::parse("-x#-y")), LEADING_DASH);
    assert_eq!(sentence(RepoInput::parse("file:///tmp/x#main")), PATH);
    assert_eq!(sentence(RepoInput::parse("team/repo#-y")), REF_DASH);
    assert_eq!(
        sentence(RepoInput::parse("team/repo#refs/heads/x")),
        REF_FULL
    );
    assert_eq!(
        sentence(RepoInput::parse(&format!("team/repo#{PIN40}"))),
        REF_COMMIT
    );
    assert_eq!(sentence(RepoInput::parse("team/repo#HEAD")), REF_AT_HEAD);
}

#[test]
fn clone_address_expands_the_github_shorthand_and_keeps_the_rest() {
    let address = |text: &str| {
        Repository {
            address: text,
            git_ref: None,
            pin: None,
        }
        .clone_address()
    };
    assert_eq!(
        address("team/repo").as_deref(),
        Some("https://github.com/team/repo.git")
    );
    assert_eq!(
        address("team/repo.git").as_deref(),
        Some("https://github.com/team/repo.git"),
        "no .git.git"
    );
    assert_eq!(
        address("team/repo.git.git").as_deref(),
        Some("https://github.com/team/repo.git.git")
    );
    for same in [
        "https://example.org/team/repo.git",
        "http://example.org:8080/team/repo",
        "ssh://git@example.org:2222/team/repo.git",
        "git@example.org:team/repo.git",
        "example.org:team/repo",
    ] {
        assert_eq!(address(same).as_deref(), Some(same));
    }
    for bad in [
        "",
        "-x",
        "--upload-pack=x",
        "file:///x",
        "ext::sh",
        "team",
        "a/b/c",
    ] {
        assert_eq!(address(bad), None, "{bad:?}");
    }
}

#[test]
fn host_names_the_host_without_user_and_port() {
    let host = |text: &'static str| {
        Repository {
            address: text,
            git_ref: None,
            pin: None,
        }
        .host()
        .map(str::to_string)
    };
    assert_eq!(host("team/repo").as_deref(), Some("github.com"));
    assert_eq!(
        host("https://example.org/team/repo").as_deref(),
        Some("example.org")
    );
    assert_eq!(
        host("http://example.org:8080/x").as_deref(),
        Some("example.org")
    );
    assert_eq!(
        host("ssh://git@example.org:2222/x").as_deref(),
        Some("example.org")
    );
    assert_eq!(
        host("git@example.org:team/repo").as_deref(),
        Some("example.org")
    );
    assert_eq!(
        host("example.org:team/repo").as_deref(),
        Some("example.org")
    );
    assert_eq!(host("c:repo").as_deref(), Some("c"));
    assert_eq!(host("-x"), None);
    assert_eq!(host("file:///x"), None);
}

#[test]
fn a_part_that_fails_its_check_gives_no_kind_no_address_and_no_command() {
    let item = item();
    let bad = [
        Repository {
            address: "--upload-pack=touch x",
            git_ref: None,
            pin: None,
        },
        Repository {
            address: "git@example.org:team/repo.git",
            git_ref: Some("--upload-pack=touch x"),
            pin: None,
        },
        Repository {
            address: "git@example.org:team/repo.git",
            git_ref: Some("main"),
            pin: Some("--upload-pack=touch x"),
        },
        Repository {
            address: "git@example.org:team/repo.git",
            git_ref: None,
            pin: Some(&PIN40[..39]),
        },
        Repository {
            address: "git@example.org:team/repo.git",
            git_ref: Some(""),
            pin: None,
        },
        Repository {
            address: "git@example.org:team/repo.git",
            git_ref: None,
            pin: Some(""),
        },
    ];
    for repository in bad {
        assert!(repository.kind().is_err(), "{repository:?}");
        assert_eq!(repository.clone_address(), None, "{repository:?}");
        assert_eq!(repository.host(), None, "{repository:?}");
        assert_eq!(
            repository.clone_command(&item, "abc123"),
            None,
            "{repository:?}"
        );
        assert_eq!(repository.git_command(), None, "{repository:?}");
    }
}

#[test]
fn the_kind_of_a_repository_is_the_first_failing_part() {
    let repository = Repository {
        address: "-x",
        git_ref: Some("-y"),
        pin: Some("z"),
    };
    assert_eq!(sentence(repository.kind()), LEADING_DASH);
    let repository = Repository {
        address: "team/repo",
        git_ref: Some("-y"),
        pin: Some("z"),
    };
    assert_eq!(sentence(repository.kind()), REF_DASH);
    let repository = Repository {
        address: "team/repo",
        git_ref: Some("main"),
        pin: Some("z"),
    };
    assert_eq!(sentence(repository.kind()), PIN_SENTENCE);
    let repository = Repository {
        address: "http://example.org/x",
        git_ref: Some("main"),
        pin: Some(PIN40),
    };
    assert_eq!(repository.kind().ok(), Some(AddressKind::Http));
}

#[test]
fn clone_command_is_the_noted_command_with_quoted_arguments() {
    let repository = Repository {
        address: "git@example.org:team/repo.git",
        git_ref: Some("main"),
        pin: Some(PIN40),
    };
    assert_eq!(
        repository.clone_command(&item(), "abc123").as_deref(),
        Some("noted repo clone '01JF3Z8K4T9XQ2M7N5P6R8S0VW' 'abc123'")
    );
    let plain = Repository {
        address: "team/repo",
        git_ref: None,
        pin: None,
    };
    assert_eq!(
        plain.clone_command(&item(), "a1b2c3").as_deref(),
        Some("noted repo clone '01JF3Z8K4T9XQ2M7N5P6R8S0VW' 'a1b2c3'")
    );
    for rid in [
        "",
        "abc12",
        "abc1234",
        "ABC123",
        "abc-23",
        "abc 23",
        "abc12'",
        "$(touch x)",
        "abc12\n",
        "-abc12",
        "\u{e9}bc123",
    ] {
        assert_eq!(repository.clone_command(&item(), rid), None, "rid {rid:?}");
    }
}

#[test]
fn git_command_is_the_plain_git_commands_char_for_char() {
    let git = |address, git_ref, pin| {
        Repository {
            address,
            git_ref,
            pin,
        }
        .git_command()
    };
    assert_eq!(
        git(
            "git@example.org:team/noted_rs.git",
            Some("main"),
            Some(PIN40)
        )
        .as_deref(),
        Some(
            &format!(
                "git clone --branch='main' -- 'git@example.org:team/noted_rs.git' 'noted_rs' && git -C 'noted_rs' switch --detach -- '{PIN40}'"
            )[..]
        )
    );
    assert_eq!(
        git("git@example.org:team/noted_rs.git", Some("main"), None).as_deref(),
        Some("git clone --branch='main' -- 'git@example.org:team/noted_rs.git' 'noted_rs'")
    );
    assert_eq!(
        git("git@example.org:team/noted_rs.git", None, None).as_deref(),
        Some("git clone -- 'git@example.org:team/noted_rs.git' 'noted_rs'")
    );
    assert_eq!(
        git("git@example.org:team/noted_rs.git", None, Some(PIN64)).as_deref(),
        Some(
            &format!(
                "git clone -- 'git@example.org:team/noted_rs.git' 'noted_rs' && git -C 'noted_rs' switch --detach -- '{PIN64}'"
            )[..]
        )
    );
    assert_eq!(
        git("team/repo", Some("release/1.0"), None).as_deref(),
        Some("git clone --branch='release/1.0' -- 'https://github.com/team/repo.git' 'repo'")
    );
    assert_eq!(
        git("https://example.org/team/repo", None, None).as_deref(),
        Some("git clone -- 'https://example.org/team/repo' 'repo'")
    );
    assert_eq!(
        git("https://example.org/team/repo/", None, None).as_deref(),
        Some("git clone -- 'https://example.org/team/repo/' 'repo'")
    );
    assert_eq!(
        git("ssh://git@example.org:2222/a/b/c.git", None, None).as_deref(),
        Some("git clone -- 'ssh://git@example.org:2222/a/b/c.git' 'c'")
    );
}

#[test]
fn git_command_falls_back_to_repo_for_a_name_git_would_not_make() {
    let command = |address: &str| {
        Repository {
            address,
            git_ref: None,
            pin: None,
        }
        .git_command()
    };
    assert_eq!(
        command("https://example.org/").as_deref(),
        Some("git clone -- 'https://example.org/' 'repo'")
    );
    assert_eq!(
        command("https://example.org/team/.git").as_deref(),
        Some("git clone -- 'https://example.org/team/.git' 'repo'")
    );
    assert_eq!(
        command("https://example.org/team/.hidden").as_deref(),
        Some("git clone -- 'https://example.org/team/.hidden' 'repo'")
    );
    assert_eq!(
        command("https://example.org/team/-x").as_deref(),
        Some("git clone -- 'https://example.org/team/-x' 'repo'")
    );
    assert_eq!(
        command("https://example.org/team/~x").as_deref(),
        Some("git clone -- 'https://example.org/team/~x' 'repo'")
    );
    assert_eq!(
        command("git@example.org:-x").as_deref(),
        None,
        "refused: no command"
    );
    assert_eq!(
        command("git@example.org:repo").as_deref(),
        Some("git clone -- 'git@example.org:repo' 'repo'")
    );
    assert_eq!(
        command("https://example.org/team/_x").as_deref(),
        Some("git clone -- 'https://example.org/team/_x' '_x'")
    );
}

#[test]
fn shell_quote_gives_single_quotes() {
    assert_eq!(shell_quote(""), "''");
    assert_eq!(shell_quote("main"), "'main'");
    assert_eq!(shell_quote("a b"), "'a b'");
    assert_eq!(shell_quote("it's"), "'it'\\''s'");
    assert_eq!(shell_quote("'"), "''\\'''");
    assert_eq!(shell_quote("''"), "''\\'''\\'''");
}

fn sh_reads_back(values: &[&str]) {
    for value in values {
        let script = format!("printf %s {}", shell_quote(value));
        let output = Command::new("/bin/sh")
            .arg("-c")
            .arg(&script)
            .env_clear()
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap();
        assert!(output.status.success(), "sh failed for {value:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            *value,
            "sh read back something else for {value:?}"
        );
    }
}

#[test]
fn shell_quote_is_read_back_unchanged_by_sh() {
    sh_reads_back(&[
        "",
        "main",
        "a b",
        "it's",
        "'",
        "''",
        "'''",
        "$(touch x)",
        "`touch x`",
        "$HOME",
        "${IFS}",
        "a\nb",
        "a\\nb",
        "a\\",
        "\\",
        "!history",
        "a;b&c|d",
        "*",
        "?",
        "[a-z]",
        "{a,b}",
        "~",
        "~root",
        "-n",
        "--upload-pack=touch x",
        "a\"b",
        "\u{e9}\u{4e2d}\u{1f980}",
        "a\tb",
        "a\u{85}b",
        "'; touch x; '",
        "\"; touch x; \"",
        "x'\\''y",
    ]);
}

#[test]
fn a_command_that_is_shown_reads_back_as_the_arguments_it_was_built_from() {
    let repository = Repository {
        address: "ssh://git@example.org:2222/team/repo.git",
        git_ref: Some("release/1.0"),
        pin: Some(PIN40),
    };
    let command = repository.git_command().unwrap();
    let script = command
        .replacen("git ", "printf '%s\\n' ", 1)
        .replace(" && git ", " && printf '%s\\n' ");
    let output = Command::new("/bin/sh")
        .arg("-c")
        .arg(&script)
        .env_clear()
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    assert!(output.status.success());
    let lines: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        lines,
        [
            "clone",
            "--branch=release/1.0",
            "--",
            "ssh://git@example.org:2222/team/repo.git",
            "repo",
            "-C",
            "repo",
            "switch",
            "--detach",
            "--",
            PIN40,
        ]
    );
}

#[test]
fn the_directory_of_a_clone_is_the_item_and_the_resource() {
    assert_eq!(
        clone_dir_name(&item(), "abc123").as_deref(),
        Some("01JF3Z8K4T9XQ2M7N5P6R8S0VW-abc123")
    );
    for rid in [
        "",
        "abc12",
        "abc1234",
        "ABC123",
        "abc/12",
        "../abc",
        "abc 12",
        "abc12\n",
        "a\u{e9}c12",
    ] {
        assert_eq!(clone_dir_name(&item(), rid), None, "rid {rid:?}");
    }
}

fn new_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::init(&dir.path().join("store"), "repository-test").unwrap();
    (dir, store)
}

#[test]
fn clone_dirs_is_empty_when_the_directory_is_missing() {
    let (_dir, store) = new_store();
    assert!(!store.state_dir().join("repos").exists());
    assert_eq!(clone_dirs(&store), BTreeSet::new());
}

#[test]
fn clone_dirs_lists_every_name_of_the_directory_with_one_read() {
    let (_dir, store) = new_store();
    let repos = store.state_dir().join("repos");
    let name = clone_dir_name(&item(), "abc123").unwrap();
    std::fs::create_dir_all(repos.join(&name)).unwrap();
    std::fs::create_dir_all(repos.join(format!(".new-{name}"))).unwrap();
    std::fs::write(repos.join(format!("{name}.lock")), b"").unwrap();
    std::fs::write(repos.join("stray"), b"x").unwrap();
    let names = clone_dirs(&store);
    assert_eq!(
        names,
        BTreeSet::from([
            name.clone(),
            format!(".new-{name}"),
            format!("{name}.lock"),
            "stray".to_string(),
        ])
    );
    assert!(names.contains(&name));
    assert!(!names.contains(&clone_dir_name(&item(), "zzz999").unwrap()));
}

#[test]
fn clone_dirs_lists_top_level_names_only_and_writes_nothing() {
    let (_dir, store) = new_store();
    let repos = store.state_dir().join("repos");
    let name = clone_dir_name(&item(), "abc123").unwrap();
    std::fs::create_dir_all(repos.join(&name).join(".git")).unwrap();
    std::fs::write(repos.join(&name).join("file"), b"x").unwrap();
    assert_eq!(clone_dirs(&store), BTreeSet::from([name]));
    let before: BTreeSet<PathBuf> = walk(store.dir());
    let _ = clone_dirs(&store);
    assert_eq!(walk(store.dir()), before);
}

fn walk(dir: &Path) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in std::fs::read_dir(&next).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path.clone());
            }
            found.insert(path);
        }
    }
    found
}

fn address_is_never_an_option(address: &str) {
    if let Ok(kind) = check_address(address) {
        assert!(address.is_ascii(), "{address:?}");
        assert!(
            address
                .bytes()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b'\'' | b'"' | b'`' | b'\\')),
            "{address:?}"
        );
        assert!(address.len() <= limits::MAX_GIT_ADDRESS_BYTES);
        let first = address.as_bytes()[0];
        assert!(
            first.is_ascii_alphanumeric(),
            "an accepted address starts with {first:?}: {address:?}"
        );
        let repository = Repository {
            address,
            git_ref: None,
            pin: None,
        };
        let clone = repository.clone_address().unwrap();
        assert!(!clone.starts_with('-'), "{clone:?}");
        assert!(
            clone.starts_with("https://")
                || clone.starts_with("http://")
                || clone.starts_with("ssh://")
                || kind == AddressKind::ScpLike,
            "{clone:?}"
        );
        assert!(repository.git_command().is_some());
        assert!(!address.contains("::"));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4000))]

    #[test]
    fn no_string_makes_a_check_panic_and_what_passes_is_never_an_option(
        text in prop_oneof![
            ".{0,80}",
            "[ -~]{0,80}",
            "(https?|ssh|git|file|ext)?(://|:|::)?[a-zA-Z0-9@:/._~%+#?\\[\\]\\\\ '\"`$-]{0,60}",
            "(git@|ssh://|https://)?[a-z0-9.-]{0,12}[:/][a-zA-Z0-9._~%/+@-]{0,40}",
        ],
    ) {
        address_is_never_an_option(&text);
        let _ = RepoInput::parse(&text);
        let _ = check_ref(&text);
        let _ = check_pin(&text);
        let _ = shell_quote(&text);
        let _ = clone_dir_name(&item(), &text);
    }

    #[test]
    fn what_passes_check_ref_is_a_plain_name(
        text in "[a-zA-Z0-9._/+@ ~^:?*\\[\\\\-]{0,40}",
    ) {
        if check_ref(&text).is_ok() {
            prop_assert!(!text.is_empty());
            prop_assert!(!text.starts_with(['-', '.', '/']));
            prop_assert!(!text.ends_with(['/', '.']));
            prop_assert!(!text.ends_with(".lock"));
            for bad in ["..", "//", "/.", ".lock/", "@", " ", "~", "^", ":", "?", "*", "[", "\\"] {
                prop_assert!(!text.contains(bad), "{text:?} holds {bad:?}");
            }
            prop_assert!(text != "HEAD");
        }
    }

    #[test]
    fn a_shell_quoted_value_stays_one_word(value in ".{0,40}") {
        let quoted = shell_quote(&value);
        prop_assert!(quoted.starts_with('\''));
        prop_assert!(quoted.ends_with('\''));
        let inner = &quoted[1..quoted.len() - 1];
        prop_assert_eq!(inner.replace("'\\''", "'"), value.clone());
        prop_assert!(!inner.replace("'\\''", "").contains('\''));
    }

    #[test]
    fn a_parsed_input_is_what_the_parts_check(
        address in "[a-z0-9@:/.#?-]{0,30}",
        git_ref in "[a-z0-9./#-]{0,12}",
    ) {
        let text = format!("{address}#{git_ref}");
        let parsed = RepoInput::parse(&text);
        let (first, rest) = text.split_once('#').unwrap();
        let expected_ok = check_address(first).is_ok() && check_ref(rest).is_ok();
        prop_assert_eq!(parsed.is_ok(), expected_ok, "{:?}", text);
        if let Ok(parsed) = parsed {
            prop_assert_eq!(parsed.address, first);
            prop_assert_eq!(parsed.git_ref.as_deref(), Some(rest));
        }
    }
}

const GIT_NEEDED: &str = "these tests need git 2.30 or newer on PATH";

/// A `git` run the way the contract's hardening tests run it: an empty environment but `PATH`,
/// a temporary `HOME` and no configuration file of the user or the system.
struct GitLab {
    dir: tempfile::TempDir,
}

impl GitLab {
    fn new() -> GitLab {
        GitLab {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn command(&self) -> Command {
        let home = self.dir.path().join("home");
        std::fs::create_dir_all(home.join("config")).unwrap();
        let work = self.dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let mut command = Command::new("git");
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .current_dir(work);
        command
    }

    fn version(&self) -> String {
        let output = self.command().arg("--version").output().expect(GIT_NEEDED);
        assert!(output.status.success(), "{GIT_NEEDED}");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn accepts_branch(&self, name: &str) -> bool {
        self.command()
            .args(["check-ref-format", "--branch"])
            .arg(name)
            .output()
            .expect(GIT_NEEDED)
            .status
            .success()
    }

    fn accepts_ref(&self, name: &str) -> bool {
        self.command()
            .args(["check-ref-format"])
            .arg(format!("refs/heads/{name}"))
            .output()
            .expect(GIT_NEEDED)
            .status
            .success()
    }
}

fn git_at_least_2_30(version: &str) -> bool {
    let numbers = version.trim_start_matches("git version ");
    let mut parts = numbers.split(|c: char| !c.is_ascii_digit());
    let major: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    (major, minor) >= (2, 30)
}

fn lab() -> GitLab {
    let lab = GitLab::new();
    let version = lab.version();
    assert!(
        git_at_least_2_30(&version),
        "{GIT_NEEDED}, found {version:?}"
    );
    lab
}

#[test]
fn the_version_check_reads_git_version_lines() {
    assert!(git_at_least_2_30("git version 2.54.0"));
    assert!(git_at_least_2_30("git version 2.30.0"));
    assert!(git_at_least_2_30("git version 2.39.5 (Apple Git-154)"));
    assert!(git_at_least_2_30("git version 3.0.0"));
    assert!(!git_at_least_2_30("git version 2.29.9"));
    assert!(!git_at_least_2_30("git version 1.9.1"));
    assert!(!git_at_least_2_30(""));
}

/// Names that git refuses, names that are special on a command line, and names that git accepts
/// and `check_ref` refuses on purpose (`repositories.md` E11 and `git check-ref-format`).
const REF_EXPERIMENTS: &[&str] = &[
    "-x",
    "--upload-pack=x",
    "a b",
    "a:b",
    "a..b",
    "a~1",
    "a^",
    "a?b",
    "a*b",
    "a[b",
    "a\\b",
    ".lock",
    "a.lock",
    "a/b.lock",
    "a.lock/b",
    ".x",
    "x.",
    "x/",
    "/x",
    "a//b",
    "a/.b",
    "@",
    "HEAD",
    "a@{b}",
    "a\nb",
    "a\tb",
    "a\u{7f}b",
    "refs/heads/main",
    "-",
    "",
    ".",
    "..",
    "/",
    "a/",
    "main ",
    " main",
    "a\"b",
    "a'b",
    "a`b",
    "a$b",
    "a;b",
    "a|b",
    "a&b",
    "a<b",
    "a>b",
    "a(b)",
    "a{b}",
    "a%b",
    "a#b",
    "a!b",
    "a,b",
    "a=b",
    "main",
    "v1.2.3",
    "release/1.0",
    "a./b",
    "x+y/z_w",
    PIN40,
    PIN64,
    "a@b",
    "m\u{e4}in",
];

const REF_ACCEPTED: &[&str] = &[
    "main",
    "master",
    "v1.2.3",
    "release/1.0",
    "feature/a_b-c+d",
    "Main",
    "a",
    "a.b",
    "a/b/c",
    "a./b",
    "heads/main",
    "refs",
    "head",
    "x-",
    "x+",
    "x_",
    "1.0",
    "a/b.c",
    "a.b.c",
    "+x",
    "_x",
    "x+y/z_w",
];

#[test]
fn check_ref_never_accepts_what_a_real_git_refuses() {
    let lab = lab();
    let mut git_refused = 0;
    for name in REF_EXPERIMENTS {
        if lab.accepts_branch(name) && lab.accepts_ref(name) {
            continue;
        }
        git_refused += 1;
        assert!(
            check_ref(name).is_err(),
            "git refuses {name:?} and check_ref accepts it"
        );
    }
    assert!(git_refused >= 30, "git refused only {git_refused} names");
    for name in REF_ACCEPTED {
        assert_eq!(check_ref(name), Ok(()), "{name:?}");
        assert!(lab.accepts_branch(name), "git refuses {name:?}");
        assert!(lab.accepts_ref(name), "git refuses refs/heads/{name}");
    }
}

#[test]
fn check_ref_is_stricter_than_git_where_the_contract_says_so() {
    let lab = lab();
    for name in [PIN40, PIN64, "@", "a@b", "m\u{e4}in"] {
        assert!(
            lab.accepts_ref(name),
            "git refuses refs/heads/{name}: this is no longer a difference"
        );
        assert!(check_ref(name).is_err(), "{name:?}");
    }
    assert!(check_ref("HEAD").is_err());
    assert!(
        lab.accepts_branch("@"),
        "git reads @ as a name of the current branch"
    );
    for option in ["-x", "--upload-pack=x", "-"] {
        assert!(
            !lab.accepts_branch(option),
            "git takes {option:?} for an option of its own: the sentence of check_ref says so"
        );
        assert!(check_ref(option).is_err());
    }
}

#[test]
fn check_ref_accepts_only_what_a_real_git_accepts_over_every_short_name() {
    let lab = lab();
    let tokens = ["a", ".", "/", "-", ".lock", "+", "_", "~"];
    let mut names = vec![String::new()];
    let mut layer = vec![String::new()];
    for _ in 0..3 {
        let mut next = Vec::new();
        for prefix in &layer {
            for token in tokens {
                next.push(format!("{prefix}{token}"));
            }
        }
        names.extend(next.iter().cloned());
        layer = next;
    }
    let (mut ours, mut refused) = (0, 0);
    for name in &names {
        if check_ref(name).is_ok() {
            ours += 1;
            assert!(
                lab.accepts_branch(name),
                "check_ref accepts {name:?}, git refuses it"
            );
            assert!(
                lab.accepts_ref(name),
                "check_ref accepts {name:?}, git refuses refs/heads/{name}"
            );
        } else {
            refused += 1;
        }
    }
    assert!(
        ours > 30,
        "only {ours} names accepted: the loop shows little"
    );
    assert!(refused > 100);
}
