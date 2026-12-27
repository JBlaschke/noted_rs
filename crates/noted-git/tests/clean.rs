//! `clean_line` (`repositories.md` §6.7), the failure sentences of §6.9, the version check and the
//! sentences of a clone's state (§7.1).

#![forbid(unsafe_code)]

use std::time::Duration;

use noted_core::limits;
use noted_git::text::{Explain, check_version, clean_line, explain};
use noted_git::{CloneFlags, CloneState, GitFailure, GitOutput, Operation};

fn has_no_control(text: &str) -> bool {
    text.chars().all(|c| {
        !c.is_control()
            && !matches!(
                c,
                '\u{200e}'
                    | '\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{061c}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{200b}'..='\u{200d}'
                    | '\u{2060}'
                    | '\u{00ad}'
                    | '\u{feff}'
                    | '\u{e0001}'
                    | '\u{e0020}'..='\u{e007f}'
            )
    })
}

#[test]
fn plain_text_is_unchanged_and_trimmed() {
    assert_eq!(
        clean_line("Receiving objects: 10% (1/10)"),
        "Receiving objects: 10% (1/10)"
    );
    assert_eq!(clean_line("  x \t"), "x");
    assert_eq!(clean_line(""), "");
    assert_eq!(clean_line("naïve — 日本語 😀"), "naïve — 日本語 😀");
}

#[test]
fn csi_sequences_are_removed_whole() {
    assert_eq!(clean_line("\u{1b}[31mred\u{1b}[0m"), "red");
    assert_eq!(clean_line("a\u{1b}[2Kb"), "ab");
    assert_eq!(clean_line("\u{1b}[1;32;4mgreen\u{1b}[m"), "green");
    assert_eq!(clean_line("x\u{1b}[?25ly"), "xy");
    assert_eq!(
        clean_line("remote: \u{1b}[31mhello\u{1b}[0m"),
        "remote: hello"
    );
}

#[test]
fn osc_sequences_are_removed_up_to_bel_or_st() {
    assert_eq!(clean_line("a\u{1b}]0;set the title\u{7}b"), "ab");
    assert_eq!(clean_line("\u{1b}]0;title\u{1b}\\text"), "text");
    assert_eq!(
        clean_line("\u{1b}]8;;http://evil.invalid/\u{1b}\\link\u{1b}]8;;\u{1b}\\"),
        "link"
    );
    assert_eq!(clean_line("a\u{1b}]52;c;aGVsbG8=\u{7}b"), "ab");
}

#[test]
fn an_incomplete_sequence_leaves_no_escape_behind() {
    for text in [
        "\u{1b}",
        "\u{1b}[",
        "\u{1b}[31",
        "\u{1b}]",
        "\u{1b}]0;never ends",
        "ab\u{1b}\u{1b}[",
        "\u{1b}[\u{7}x",
    ] {
        let cleaned = clean_line(text);
        assert!(has_no_control(&cleaned), "{text:?} gave {cleaned:?}");
    }
}

#[test]
fn eight_bit_csi_and_every_other_control_character_is_removed() {
    assert_eq!(clean_line("\u{9b}31mred"), "31mred");
    assert_eq!(clean_line("a\u{9d}0;title\u{9c}b"), "a0;titleb");
    assert_eq!(clean_line("a\0b\u{7f}c\u{1}d\te\u{85}f"), "abcdef");
    for code in (0u32..=0x1f).chain(0x7f..=0x9f) {
        let c = char::from_u32(code).unwrap();
        let cleaned = clean_line(&format!("a{c}b"));
        assert_eq!(cleaned, "ab", "U+{code:04X}");
    }
}

#[test]
fn bidirectional_controls_are_removed() {
    assert_eq!(
        clean_line(
            "a\u{202e}b\u{202d}c\u{202a}\u{202b}\u{202c}d\u{2066}e\u{2067}\u{2068}\u{2069}f\u{200e}\u{200f}\u{061c}g"
        ),
        "abcdefg"
    );
}

/// R174a-G4: the line and paragraph separators and every format character (Cf) draw nothing or
/// move the text around them; a line that holds one can hide or split what the person reads.
#[test]
fn line_separators_and_format_characters_are_removed() {
    for (name, c) in [
        ("line separator", '\u{2028}'),
        ("paragraph separator", '\u{2029}'),
        ("zero-width space", '\u{200b}'),
        ("byte order mark", '\u{feff}'),
        ("soft hyphen", '\u{00ad}'),
        ("word joiner", '\u{2060}'),
        ("tag character A", '\u{e0041}'),
        ("zero-width non-joiner", '\u{200c}'),
        ("zero-width joiner", '\u{200d}'),
        ("invisible times", '\u{2062}'),
        ("deprecated format character", '\u{206f}'),
        ("Arabic number sign", '\u{0600}'),
        ("Arabic end of ayah", '\u{06dd}'),
        ("Syriac abbreviation mark", '\u{070f}'),
        ("Mongolian vowel separator", '\u{180e}'),
        ("interlinear annotation anchor", '\u{fff9}'),
        ("Kaithi number sign", '\u{110bd}'),
        ("hieroglyph format control", '\u{13430}'),
        ("shorthand format control", '\u{1bca0}'),
        ("musical begin beam", '\u{1d173}'),
        ("language tag", '\u{e0001}'),
        ("cancel tag", '\u{e007f}'),
    ] {
        let cleaned = clean_line(&format!("a{c}b"));
        assert_eq!(cleaned, "ab", "{name}: U+{:04X}", c as u32);
    }
    assert_eq!(clean_line("\u{2028}\u{feff}\u{200b}  ok\u{2029}"), "ok");
    assert_eq!(
        clean_line("lo\u{200b}ok\u{2028}here: \u{202e}evil"),
        "lookhere: evil"
    );
}

#[test]
fn letters_marks_spaces_and_emoji_stay() {
    assert_eq!(clean_line("é"), "é");
    assert_eq!(clean_line("日本"), "日本");
    assert_eq!(clean_line("😀"), "😀");
    assert_eq!(clean_line("e\u{301}"), "e\u{301}");
    // Next to the removed ranges, and not format characters.
    for c in [
        '\u{00ac}',
        '\u{00ae}',
        '\u{0606}',
        '\u{061b}',
        '\u{06de}',
        '\u{0710}',
        '\u{180d}',
        '\u{200a}',
        '\u{2010}',
        '\u{2027}',
        '\u{202f}',
        '\u{205f}',
        '\u{2070}',
        '\u{fe0f}',
        '\u{fefc}',
        '\u{fffc}',
        '\u{e0100}',
    ] {
        let text = format!("a{c}b");
        assert_eq!(clean_line(&text), text, "U+{:04X}", c as u32);
    }
    // The joiner of an emoji sequence is a format character: the sequence falls apart into its
    // emoji, which stay.
    assert_eq!(
        clean_line("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}"),
        "\u{1f468}\u{1f469}\u{1f467}"
    );
    assert_eq!(
        clean_line("\u{1f3f4}\u{e0067}\u{e0062}\u{e007f}"),
        "\u{1f3f4}"
    );
}

#[test]
fn a_carriage_return_never_survives_and_a_progress_stream_splits_into_clean_lines() {
    assert_eq!(clean_line("a\rb"), "ab");
    assert_eq!(clean_line("\r"), "");
    let stream = "Receiving objects:  10%\rReceiving objects:  20%\r\nResolving deltas: 100%\n";
    let lines: Vec<String> = stream
        .split(['\r', '\n'])
        .map(clean_line)
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(
        lines,
        [
            "Receiving objects:  10%",
            "Receiving objects:  20%",
            "Resolving deltas: 100%"
        ]
    );
}

#[test]
fn a_line_is_cut_at_300_characters_with_an_ellipsis() {
    let long = "a".repeat(1000);
    let cut = clean_line(&long);
    assert_eq!(cut.chars().count(), 300);
    assert!(cut.ends_with('…'));
    assert_eq!(&cut[..299], &long[..299]);

    let exact = "b".repeat(300);
    assert_eq!(clean_line(&exact), exact);
    let one_over = "c".repeat(301);
    let cut = clean_line(&one_over);
    assert_eq!(cut.chars().count(), 300);
    assert!(cut.ends_with('…'));

    let wide = "é".repeat(400);
    assert_eq!(clean_line(&wide).chars().count(), 300);
    let emoji = "😀".repeat(400);
    assert_eq!(clean_line(&emoji).chars().count(), 300);
}

#[test]
fn the_length_is_counted_after_the_controls_are_removed() {
    let text = format!("{}{}", "\u{1b}[31m".repeat(500), "x".repeat(300));
    assert_eq!(clean_line(&text), "x".repeat(300));
}

/// A deterministic walk over strings of the characters that matter: never a panic, never a
/// control, bidi, separator or format character left, never longer than 300, and cleaning twice
/// changes nothing.
#[test]
fn any_text_comes_out_clean_short_trimmed_and_stable() {
    let alphabet: Vec<char> = vec![
        '\u{1b}',
        '[',
        ']',
        '\\',
        '\u{7}',
        '\r',
        '\n',
        '\u{9b}',
        '\u{9d}',
        '\u{9c}',
        '\u{202e}',
        '\u{2066}',
        '\u{061c}',
        'a',
        '1',
        ';',
        'm',
        ' ',
        '…',
        '\0',
        '\u{7f}',
        '?',
        '0',
        'K',
        '😀',
        '\u{2028}',
        '\u{2029}',
        '\u{200b}',
        '\u{200d}',
        '\u{feff}',
        '\u{00ad}',
        '\u{e0041}',
    ];
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..20_000 {
        let length = (next() % 60) as usize + if round % 100 == 0 { 400 } else { 0 };
        let text: String = (0..length)
            .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
            .collect();
        let cleaned = clean_line(&text);
        assert!(has_no_control(&cleaned), "{text:?} gave {cleaned:?}");
        assert!(cleaned.chars().count() <= 300, "{text:?}");
        assert_eq!(cleaned, cleaned.trim(), "{text:?}");
        assert_eq!(clean_line(&cleaned), cleaned, "{text:?}");
    }
}

fn output(code: Option<i32>, lines: &[&str]) -> GitOutput {
    GitOutput {
        code,
        stdout: Vec::new(),
        stderr_tail: lines.iter().map(|line| (*line).to_string()).collect(),
    }
}

fn ctx() -> Explain<'static> {
    Explain {
        host: "example.org",
        git_ref: Some("dev"),
        item: "ITEM",
        rid: "abc123",
    }
}

fn said(code: i32, lines: &[&str]) -> String {
    match explain(&output(Some(code), lines), &ctx()) {
        GitFailure::Git(sentence) => sentence,
        other => panic!("not a git sentence: {other:?}"),
    }
}

#[test]
fn the_failure_sentences_of_the_design_one_by_one() {
    let login = "git could not log in to example.org (it needs a key or a password); where git can ask, run: noted repo clone ITEM abc123";
    for line in [
        "fatal: Authentication failed for 'https://example.org/team/repo.git/'",
        "fatal: could not read Username for 'https://example.org': terminal prompts disabled",
        "fatal: could not read Password for 'https://git@example.org': terminal prompts disabled",
        "git@example.org: Permission denied (publickey).",
    ] {
        assert_eq!(said(128, &[line]), login, "{line}");
    }
    assert_eq!(
        said(128, &["Host key verification failed."]),
        "ssh does not know the key of example.org yet; connect once with: ssh git@example.org"
    );
    for line in [
        "ERROR: Repository not found.",
        "fatal: 'team/repo.git' does not appear to be a git repository",
        "fatal: repository 'https://example.org/team/repo.git/' not found",
    ] {
        assert_eq!(
            said(128, &[line]),
            "the repository was not found, or you may not read it",
            "{line}"
        );
    }
    for line in [
        "fatal: Remote branch dev not found in upstream origin",
        "fatal: couldn't find remote ref refs/heads/dev",
    ] {
        assert_eq!(
            said(128, &[line]),
            "the branch or tag 'dev' is not in the repository",
            "{line}"
        );
    }
    assert_eq!(
        said(128, &["fatal: transport 'file' not allowed"]),
        "git refused the address: only https, http and ssh are allowed"
    );
    for line in [
        "fatal: unable to access 'https://example.org/x.git/': Could not resolve host: example.org",
        "ssh: connect to host example.org port 22: Connection timed out",
        "ssh: connect to host example.org port 22: Connection refused",
        "fatal: unable to access 'https://example.org/x.git/': Failed to connect",
    ] {
        assert_eq!(said(128, &[line]), "could not reach example.org", "{line}");
    }
    assert_eq!(
        said(128, &["fatal: write error: No space left on device"]),
        "the disk is full"
    );
}

#[test]
fn no_reference_still_gives_a_sentence_for_a_missing_branch() {
    let context = Explain {
        git_ref: None,
        ..ctx()
    };
    let failure = explain(
        &output(Some(128), &["fatal: couldn't find remote ref HEAD"]),
        &context,
    );
    assert_eq!(
        failure.to_string(),
        "the default branch of the repository was not found"
    );
}

#[test]
fn the_first_matching_row_wins() {
    let sentence = said(
        128,
        &[
            "fatal: unable to access 'https://example.org/x.git/': The requested URL returned error: 401",
            "fatal: Authentication failed for 'https://example.org/x.git/'",
        ],
    );
    assert!(
        sentence.starts_with("git could not log in to example.org"),
        "{sentence}"
    );
}

#[test]
fn anything_else_says_the_exit_code_and_the_last_cleaned_lines() {
    assert_eq!(
        said(128, &["fatal: something nobody expected"]),
        "git failed (exit 128): fatal: something nobody expected"
    );
    assert_eq!(
        said(1, &["", "   ", "fatal: x"]),
        "git failed (exit 1): fatal: x"
    );
    assert_eq!(said(2, &[]), "git failed (exit 2): it printed no message");
    let failure = explain(&output(None, &["Terminated"]), &ctx());
    assert_eq!(
        failure.to_string(),
        "git failed (a signal ended it): Terminated"
    );

    let many: Vec<String> = (1..=20).map(|n| format!("line {n}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let sentence = said(128, &refs);
    let lines = sentence.strip_prefix("git failed (exit 128): ").unwrap();
    assert_eq!(lines.split("; ").count(), limits::GIT_MESSAGE_LINES);
    assert!(lines.ends_with("line 20"));
    assert!(!lines.contains("line 8;") && lines.starts_with("line 9"));
}

#[test]
fn a_sentence_holds_no_control_character_whatever_git_or_the_address_said() {
    let hostile = "fatal: \u{1b}[31mboom\u{1b}[0m \u{1b}]0;title\u{7}\u{202e}x\r";
    let sentence = said(128, &[hostile]);
    assert_eq!(sentence, "git failed (exit 128): fatal: boom x");
    let context = Explain {
        host: "evil\u{1b}[31m.org\u{202e}",
        git_ref: Some("a\u{1b}b"),
        item: "I\u{7}",
        rid: "r\u{1b}",
    };
    for line in [
        "Host key verification failed.",
        "fatal: Authentication failed",
        "fatal: Remote branch x not found",
        "Could not resolve host",
    ] {
        let sentence = explain(&output(Some(128), &[line]), &context).to_string();
        assert!(has_no_control(&sentence), "{sentence:?}");
    }
}

#[test]
fn a_host_that_is_missing_is_named_the_host() {
    let context = Explain { host: "", ..ctx() };
    let failure = explain(&output(Some(128), &["Could not resolve host: x"]), &context);
    assert_eq!(failure.to_string(), "could not reach the host");
}

#[test]
fn the_other_failures_have_the_sentences_of_the_design() {
    assert_eq!(
        GitFailure::Busy.to_string(),
        "another noted process is working on this clone"
    );
    assert_eq!(GitFailure::Stopped.to_string(), "stopped");
    assert_eq!(
        GitFailure::TimedOut(limits::GIT_CLONE_TIMEOUT).to_string(),
        "git took longer than 30 minutes and was stopped"
    );
    assert_eq!(
        GitFailure::TimedOut(limits::GIT_FETCH_TIMEOUT).to_string(),
        "git took longer than 10 minutes and was stopped"
    );
    assert_eq!(
        GitFailure::TimedOut(limits::GIT_LOCAL_TIMEOUT).to_string(),
        "git took longer than 30 seconds and was stopped"
    );
    assert_eq!(
        GitFailure::TimedOut(Duration::from_secs(60)).to_string(),
        "git took longer than 1 minute and was stopped"
    );
    assert_eq!(
        GitFailure::TooBig(limits::CLONE_MAX_BYTES).to_string(),
        "the clone passed 2 GiB and was stopped; use --depth 1, or --max-size 8G"
    );
    assert_eq!(
        GitFailure::TooBig(500 << 20).to_string(),
        "the clone passed 500 MiB and was stopped; use --depth 1, or --max-size 2000M"
    );
    assert_eq!(
        GitFailure::Stale.to_string(),
        "the item changed while git was running; nothing was written; run it again"
    );
    assert_eq!(
        GitFailure::BadValue("this address fails its check: x".into()).to_string(),
        "this address fails its check: x"
    );
    assert_eq!(
        GitFailure::NotAllowed(
            "the clone has tracked changes (or commits on no branch); nothing was moved".into()
        )
        .to_string(),
        "the clone has tracked changes (or commits on no branch); nothing was moved"
    );
    assert_eq!(
        GitFailure::Git("could not reach example.org".into()).to_string(),
        "could not reach example.org"
    );
}

#[test]
fn a_git_older_than_2_30_is_refused_with_a_sentence() {
    assert_eq!(check_version(b"git version 2.30.0\n").unwrap(), (2, 30));
    assert_eq!(
        check_version(b"git version 2.39.5 (Apple Git-154)\n").unwrap(),
        (2, 39)
    );
    assert_eq!(
        check_version(b"git version 2.54.0.windows.1\n").unwrap(),
        (2, 54)
    );
    assert_eq!(check_version(b"git version 3.0.1\n").unwrap(), (3, 0));
    let old = check_version(b"git version 2.17.1\n").unwrap_err();
    assert_eq!(
        old.to_string(),
        "git 2.17 is too old; noted needs 2.30 or newer"
    );
    let older = check_version(b"git version 1.8.3.1\n").unwrap_err();
    assert_eq!(
        older.to_string(),
        "git 1.8 is too old; noted needs 2.30 or newer"
    );
    for garbage in [
        &b""[..],
        b"hello\n",
        b"git version \n",
        b"git version x.y\n",
        b"\xff\xfe",
    ] {
        assert!(check_version(garbage).is_err(), "{garbage:?}");
    }
}

const PIN: &str = "4f0b6a5c0d3e9a1b2c3d4e5f60718293a4b5c6d7";
const HEAD: &str = "9aa1c20e7d6c5b4a39281706f5e4d3c2b1a09f8e";

fn flags() -> CloneFlags {
    CloneFlags::default()
}

#[test]
fn the_sentence_of_each_state() {
    let at_pin = |branch: Option<&str>, flags| CloneState::AtPin {
        commit: PIN.into(),
        branch: branch.map(str::to_string),
        flags,
    };
    let rows: Vec<(CloneState, &str)> = vec![
        (CloneState::NoClone, "no clone on this device"),
        (
            CloneState::Broken,
            "the clone directory is not a git repository; move it away and run noted repo clone",
        ),
        (
            CloneState::Elsewhere {
                origin: "https://example.org/other.git".into(),
                expected: "https://example.org/team/repo.git".into(),
            },
            "the clone's origin is https://example.org/other.git; the reference says https://example.org/team/repo.git",
        ),
        (
            CloneState::NoPin { flags: flags() },
            "not pinned; noted repo update pins the tip",
        ),
        (at_pin(Some("main"), flags()), "at the pin 4f0b6a5 (main)"),
        (at_pin(None, flags()), "at the pin 4f0b6a5 (detached)"),
        (
            at_pin(
                Some("main"),
                CloneFlags {
                    tracked_changes: true,
                    ..flags()
                },
            ),
            "at the pin 4f0b6a5 (main), tracked changes",
        ),
        (
            at_pin(
                None,
                CloneFlags {
                    operation: Some(Operation::Bisect),
                    ..flags()
                },
            ),
            "at the pin 4f0b6a5 (detached), a bisect is in progress",
        ),
        (
            CloneState::Behind {
                by: 3,
                flags: flags(),
            },
            "behind the pin by 3 commits: another device pinned a newer commit; noted repo clone moves this one",
        ),
        (
            CloneState::Behind {
                by: 1,
                flags: flags(),
            },
            "behind the pin by 1 commit: another device pinned a newer commit; noted repo clone moves this one",
        ),
        (
            CloneState::Ahead {
                by: 2,
                flags: flags(),
            },
            "ahead of the pin by 2 commits",
        ),
        (
            CloneState::Diverged {
                head: HEAD.into(),
                pin: PIN.into(),
                flags: flags(),
            },
            "HEAD 9aa1c20 is not on the line of the pin 4f0b6a5",
        ),
        (
            CloneState::PinMissing {
                pin: PIN.into(),
                flags: flags(),
            },
            "the pin 4f0b6a5 is not in this clone; noted repo clone fetches it",
        ),
    ];
    for (state, sentence) in rows {
        assert_eq!(state.to_string(), sentence);
    }
}

#[test]
fn the_flags_are_written_in_one_order_and_each_operation_has_its_noun() {
    let all = CloneFlags {
        tracked_changes: true,
        head_on_no_ref: true,
        shallow: true,
        operation: Some(Operation::Rebase),
    };
    let state = CloneState::Ahead { by: 2, flags: all };
    assert_eq!(
        state.to_string(),
        "ahead of the pin by 2 commits, tracked changes, HEAD on no branch or tag (commits would be lost by moving), shallow, a rebase is in progress"
    );
    for (operation, noun) in [
        (Operation::Rebase, "a rebase"),
        (Operation::Merge, "a merge"),
        (Operation::CherryPick, "a cherry-pick"),
        (Operation::Revert, "a revert"),
        (Operation::Bisect, "a bisect"),
    ] {
        let state = CloneState::NoPin {
            flags: CloneFlags {
                operation: Some(operation),
                ..flags()
            },
        };
        assert_eq!(
            state.to_string(),
            format!("not pinned, {noun} is in progress; noted repo update pins the tip")
        );
    }
}

#[test]
fn a_state_sentence_holds_no_control_character_from_the_clone() {
    let state = CloneState::Elsewhere {
        origin: "https://x\u{1b}[31m.invalid/\u{202e}".into(),
        expected: "https://e\u{7}.invalid/".into(),
    };
    assert!(has_no_control(&state.to_string()));
    let state = CloneState::AtPin {
        commit: format!("\u{1b}[31m{PIN}"),
        branch: Some("ma\u{1b}]0;t\u{7}in".into()),
        flags: flags(),
    };
    let sentence = state.to_string();
    assert!(has_no_control(&sentence), "{sentence:?}");
    assert!(sentence.contains("(main)"), "{sentence:?}");
}
