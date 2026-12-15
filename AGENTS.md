# Instructions for agents working on `noted`

`noted` tracks notes, todos and activities in plain files, with a terminal UI, a web dashboard
and sync against a server. It is built as a set of work packages (WPs), each carried out by one
agent. An orchestrator dispatches the WPs, checks the results and merges them.

Read this file first, every time.

## Where things are

| File | What it is |
|---|---|
| `docs/DESIGN.md` | The contract: decisions (§2), layout and dependencies (§3), file formats (§4), interfaces (§5), behaviour (§6–§11). |
| `docs/PLAN.md` | The work packages: what each owns, what it must do, how it is accepted. |
| `docs/work/BOARD.md` | The state of every WP. Only the orchestrator edits it. |

## Your assignment

Your prompt names one WP, a **worktree directory** and a **branch**. Before you write anything:

1. Read this file, `docs/DESIGN.md` §2 and §3, the sections your prompt lists, and your WP's
   entry in `docs/PLAN.md`.
2. Read the code your WP builds on. Signatures already in the code are the contract; where the
   code and `DESIGN.md` §5 differ, the code wins and you mention the difference in your report.

## Rules

1. **Work only in your worktree directory.** Give every shell command that directory as its
   working directory and use absolute paths inside it for every file you read or write. The
   main checkout and other worktrees belong to others: never read results from them, never
   write to them.
2. **Stay inside "Owns".** Change only the files your WP owns. You may add a dependency to a
   crate's `Cargo.toml` only if it is already in `[workspace.dependencies]`. Never edit
   `docs/PLAN.md` or `docs/work/BOARD.md`.
3. **The contract is `docs/DESIGN.md`.** If your WP cannot be done as specified, or the
   specification is ambiguous or contradicts itself:
   * tier **H**: choose, change `docs/DESIGN.md` in the same branch, and list the change in
     your report;
   * tier **M** or **L**: if the question is small and local to your own files, choose the
     simplest reading and list it under "Assumptions" in your report; otherwise stop and report
     the question. Do not change another WP's files to get unblocked.
4. **One mutation path.** Front ends (CLI, TUI, web) change the store only through
   `noted_core::ops`. Every bound comes from `noted_core::limits`.
5. **Do not replace a stub that is not yours.** Other modules may still contain `todo!()`
   bodies. If your tests need behaviour that is not there yet, say so in your report; do not
   implement it and do not work around it with a private copy.
6. **Tests come with the code.** They need no network and no terminal. Tests that need the
   internet are `#[ignore]`d with the reason. Do not weaken, delete or `#[ignore]` a test to
   make it pass; do not add `#[allow(...)]` to silence clippy without a comment that says why.
7. **No new dependency** unless `docs/DESIGN.md` §3 lists it. Tier **H** may add a line there
   (and to `[workspace.dependencies]`) with the reason in the report; others stop and ask.
8. **Never push, never merge, never touch `main`, never rewrite history, never delete a
   branch or worktree.** Commit only on your branch.
9. **No secrets and no personal data** in code, tests, fixtures or logs. Tokens and passwords
   in tests are obviously fake values.

## Done means

Run these in your worktree; all must pass before you report success:

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

and every item of your WP's "Accept" list holds, each one shown by a test or by a command whose
output you looked at. Then commit on your branch. Use short imperative subjects that begin with
the WP id, for example `WP-12: journal reconcile after a crash`. Several commits are fine. Leave
the worktree clean (`git status --short` prints nothing).

If a gate fails because of code outside your WP, do not fix that code: report it.

Commit as you go (after each part that compiles), not only at the end: a run can be cut off, and
only what is committed is kept. Intermediate commits need not pass the gates; the last one must.

## Conventions the skeleton set

* **Stub files** start with `// Stub of WP-00: WP-NN implements this file and removes this
  attribute.` and `#![allow(unused_variables, dead_code)]`. When you implement a file, remove
  both lines. A file with that comment naming another WP is not yours.
* **Dependencies are complete.** Every crate already lists what its WPs will use, and CI builds
  with `--locked`. Do not add or remove a dependency and do not change `Cargo.lock`. If you
  truly need one that is missing, that is a question for your report (tier H: rule 7).
* **Module lists are complete.** Every file of `DESIGN.md` §3 exists and is declared. You should
  not need to edit a `lib.rs`, `mod.rs`, the server's route table (`app::routes`) or the TUI's
  `app.rs` unless your WP owns it.
* **Shared test files** that any WP may edit for its own lines only:
  `crates/noted/tests/skeleton.rs` (a WP that implements a command moves its line from
  `NOT_IMPLEMENTED` to `IMPLEMENTED`), and `tests/fixtures/` together with its `README.md` and
  the counts in `crates/noted-core/tests/fixtures.rs` (only when a fixture is wrong; say so in
  the report).
* **Fixtures.** `tests/fixtures/README.md` lists the trees and the numbers tests may rely on.
  Copy a store to a temporary directory before opening it: `Store::open` creates `.noted/`.
* **rustdoc.** Text such as `<store>` in a doc comment or in clap help is read as an HTML tag
  and fails `cargo doc -D warnings`; write `STORE` or use backticks. A link to the type `Hash`
  is ``[`struct@Hash`]``.
* **Rework (M8, WP-80 … WP-89).** `docs/PLAN.md` §4 "M8" has three more rules: looks change
  and behaviour does not; look at what you built before you report; use the shared vocabulary.
  WP-80 and WP-85 add the modules and stylesheet files of the rework as stubs. On the server
  each page WP edits only its own file under `assets/css/`, takes components from `base.css`
  and helpers from `pages/layout.rs`, gets the index from `AppState` (no `Index::build` in a
  page) and marks what `app.js` enhances with the `data-` attributes of `DESIGN.md` §10.3. In
  the TUI, region headings, rows, colours and wrapped text come from `theme.rs` and
  `widgets/`; a view draws no border and no reversed row (`DESIGN.md` §9 "Model").
* **Server.** Fill in handler bodies in your page module. Form structs do not declare `csrf`
  (`CsrfForm<T>` checks it). A stale save (409) or invalid input (422) renders the form again
  and is not a `PageError`. Store, sync and archive calls go inside `AppState::blocking`. Use
  `maud::Html`.
* **TUI.** The routing rules are at the top of `crates/noted-tui/src/app.rs`. A view touches
  only its own file and its own state struct, and changes the current view with
  `Effect::Msg(Msg::Go(..))`. `drive` and `render_to_string` are the test helpers.
* **HTTP client.** A `ureq` agent gets `rustls::crypto::ring::default_provider()` in its
  `TlsConfig`; no default provider is installed. The archive fetcher connects to one of
  `FetchRequest::addrs` and never resolves the host a second time.
* **Tests that start a server from `noted-sync`** go under `crates/noted-sync/tests/`
  (`noted-server` is only a dev-dependency there).

## Report

End with a report in this form. It is read by the orchestrator, who has not seen your work.

```
WP-NN <title>: DONE | PARTIAL | BLOCKED
Branch: wp/NN, commits: <short hashes>
Built: <what now exists, 3-8 lines>
Accept:
  - <accept item>: <how it was shown: test name or command>   (one line per item)
Gates: fmt <ok|fail>, clippy <ok|fail>, test <ok|fail> (<n> passed, <n> ignored)
Assumptions: <choices you made where the contract was silent, or "none">
Contract changes: <edits to docs/DESIGN.md, or "none">
Open: <what is not done, known defects, questions, or "none">
```

Say plainly when something failed, was skipped or was not verified. A report of PARTIAL with an
exact list of what is missing is worth more than DONE with a gap.

## Code style

* Formatting is whatever `cargo fmt` produces with the repository's `rustfmt.toml`. Do not
  format by hand against it.
* Edition 2024, MSRV 1.88. Every crate has `#![forbid(unsafe_code)]`.
* Library crates return typed errors (`thiserror`); `anyhow` is used only in the binary crate
  and at the top of `noted-server` and `noted-tui` as `DESIGN.md` §5.6 shows. No `unwrap()` or
  `expect()` on anything that comes from a file, the network or the user; in tests they are
  fine.
* Reading is tolerant, writing is strict (D21): never panic on stored data.
* Names follow `DESIGN.md`. Do not rename a public item of §5.
* Public items get a one-line doc comment. Other comments only where the code alone does not
  show why.
* Keep modules small and functions pure where the design calls them pure (`merge3`, the TUI
  `update`, tree row building), so that they are tested without a store, terminal or network.
* Tests: unit tests beside the code in `#[cfg(test)] mod tests`; tests that need the fixtures
  or several crates go under the crate's `tests/`. Fixture stores are copied to a temporary
  directory before a test writes to them.
* Text shown to users: plain sentences, no trailing full stop in one-line errors, lower-case
  first letter, as `noted: error: item 01J… not found`.
