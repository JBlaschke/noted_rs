//! Keep the README commands in sync with the binary's clap definition.

use std::collections::BTreeMap;
use std::process::Command;

const README: &str = include_str!("../../../README.md");

fn collect_help(
    path: &[&str],
    children: &mut BTreeMap<String, Vec<String>>,
    reference: &mut Vec<String>,
) {
    let output = Command::new(env!("CARGO_BIN_EXE_noted"))
        .args(path.iter())
        .arg("--help")
        .env("COLUMNS", "100")
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "help failed for {path:?}");
    let help = String::from_utf8(output.stdout).unwrap();
    let Some((_, commands)) = help.split_once("\nCommands:\n") else {
        return;
    };
    for line in commands.lines().take_while(|line| !line.is_empty()) {
        let (name, description) = line.trim().split_once(' ').unwrap();
        // Clap adds the same help command at every nesting level.
        if name == "help" && !path.is_empty() {
            continue;
        }
        children
            .entry(path.join(" "))
            .or_default()
            .push(name.into());
        let mut subpath = path.to_vec();
        subpath.push(name);
        reference.push(format!(
            "noted {} — {}",
            subpath.join(" "),
            description.trim()
        ));
        if name != "help" {
            collect_help(&subpath, children, reference);
        }
    }
}

#[test]
fn readme_commands_match_clap_help() {
    let mut children = BTreeMap::new();
    let mut reference = Vec::new();
    collect_help(&[], &mut children, &mut reference);

    let (guide, documented) = README.split_once("```text\n").unwrap();
    assert_eq!(
        documented.split_once("```\n").unwrap().0.trim_end(),
        reference.join("\n")
    );

    // Inline commands use backticks. Shell examples put the command path before its arguments.
    let mut parts = guide.split("```sh\n");
    let inline = |prose: &str| {
        prose
            .split('`')
            .skip(1)
            .step_by(2)
            .filter_map(|span| span.strip_prefix("noted "))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let mut examples = inline(parts.next().unwrap());
    for part in parts {
        let (shell, prose) = part.split_once("```\n").unwrap();
        examples.extend(shell.lines().filter_map(|line| {
            let line = line
                .trim()
                .strip_prefix("sudo -H -u noted ")
                .unwrap_or(line.trim());
            line.strip_prefix("noted ")
                .or_else(|| line.strip_prefix("/usr/local/bin/noted "))
                .map(str::to_owned)
        }));
        examples.extend(inline(prose));
    }
    for example in examples {
        let mut path = String::new();
        for word in example.split_whitespace() {
            let Some(commands) = children.get(&path) else {
                break;
            };
            if matches!(word, "--help" | "--version") {
                break;
            }
            assert!(
                commands.iter().any(|name| name == word),
                "unknown command in `noted {example}`"
            );
            if !path.is_empty() {
                path.push(' ');
            }
            path.push_str(word);
        }
    }
}
