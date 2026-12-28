# Repositories: the design of M12

Written by WP-170 (tier H, documents only) on 2026-12-25 from `docs/work/ui-feedback-2.md`
("The owner's answers to Q30 and Q31" and "…on how a repository is cloned"). It follows the form
of `ui-rework-2.md` and **replaces its §4 "C. Git repositories as resources"** and the
repository parts of M11 (D48, D49, Q30, Q31, Q33, Q38, Q41, WP-157a, WP-157b, WP-158, WP-159,
and the repository lines of WP-161 and WP-162), which were written for a reference that `noted`
never follows and were never built. The contract is D48 to D53 and the parts of `DESIGN.md`
marked "**Changed (M12)**"; the plan is `docs/PLAN.md` M12. The owner has seen none of this.

What I read, I read in the code and give as `file:line` (lines of the tree at `bcb8cb4`). What I
could try, I tried **locally and offline** with `/usr/bin/git` 2.54.0 (Apple Git-157) in a
temporary lab under `target/wp170/lab` (a bare repository `src.git` with the branches `main` and
`feature`, the tag `v1`, and a `work` clone that pushed to it; `GIT_CONFIG_GLOBAL=/dev/null` and
`GIT_CONFIG_NOSYSTEM=1` unless a line says otherwise). Never the network, never `gh`; `gh` 
is installed (`/opt/homebrew/bin/gh`) and I ran only `gh --version` and `gh repo clone --help`.
§2 lists every experiment with the command and what it showed, and §2.3 lists what I could
not try. Where a claim has no experiment, it says "not tried".

## 0. The owner's answers, and what each becomes

| The owner said | Becomes | Where |
|---|---|---|
| Q30: "It's a git-cloneably URI (HTTP(s), SSH, or GH CLI identifier + possibly a branch, e.g. `#main`). Please clone it, and keep the reference in case folks want to refer to a different version. I care about vendoring + easily finding related repos." | A repository resource holds the **reference** (address, branch or tag) and the **pin** (a commit); a command clones it into a directory of this device | §3, §5, §6 |
| Q31: "New schema is fine if there is a way to migrate an old one … I don't want to be bogged down with schema hacking." | **Schema 3**, raised in place by the one mechanism of schema 2 when the first repository is written; nothing else moves; an older build refuses | §4 (D50) |
| 1. "only grab the contents of the repo on the device — `sync` shouldn't even trigger an automatic `git pull`" | The clone is **this device's**, in `.noted/repos/`, never synced; sync, open, start and every page draw run no `git` | §5, D51 |
| 2. "Laptop only" | `noted serve` runs no `git` and cannot: the server crate has no dependency on the crate that runs it | §8 |
| 3. "noted records the commit it cloned and never moves it on its own; `noted repo update` fetches and pins again" | `git_pin`, written by `pin_repository` with the item's version; moved only by `noted repo update` (or the TUI's key) | §3, §7 |
| 4. "just use whichever git is on the `$PATH`" | `git` of `$PATH`, run as a child with an explicit argument vector and a fixed environment; no library, no `gh` | §6, D52 |

The ten decisions in one place (each with its reason in the section named):

1. **Stored form** (§3): three keys in `[[resources]]`: `git` (the address as typed, without
   `#BRANCH`), `git_ref` (a branch or tag), `git_pin` (a commit id). A resource is a link, a file
   or a repository. The three keys are merged as one value.
2. **Schema** (§4): schema 3, raised in place when the first repository is written, by the same
   op-level mechanism as schema 2; levels instead of "two schemas" in the code.
3. **The clone** (§5): `.noted/repos/ITEMID-RID/`, named from two ids and nothing else, made in a
   sibling directory and renamed into place; found by `noted repo path` or a TUI key.
4. **`git`** (§6): an argument vector without a shell; `--` before every positional; one fixed
   environment; `GIT_ALLOW_PROTOCOL=http:https:ssh`; hooks, `fsmonitor`, templates and
   submodules switched off; no prompt in the TUI; every line of output cleaned before it is shown.
5. **Update and local changes** (§7): `update` fetches the reference's tip, pins it, and moves the
   clone only when that cannot lose anything; otherwise it refuses.
6. **Delete** (§7.7): deleting the resource keeps the clone, as deleting a file resource keeps its
   bytes (Q23); `doctor` lists clones that no resource names.
7. **Ops and runner** (§8): pure parts in `noted-core` (`repository.rs`, three ops); the process
   runner in a **new crate `noted-git`** that `noted-server` and `noted-sync` do not depend on;
   a `GitRunner` trait with a fake; the pin is one versioned write after git has answered.
8. **CLI** (§9): `noted repo add | clone | update | status | path | edit`.
9. **TUI and browser** (§10, §11): keys in the Resources panel and a worker of its own for git;
   the browser shows the reference, the pin and a copy-able command, and adds, edits and deletes
   the reference without a script.
10. **Tests** (§12): fake-runner tests for logic, real `git` against a local bare repository for
    the command lines; nothing needs the network.

## 1. What stays

Everything in AGENTS.md "M10" "What stays" and "M11" "What stays" holds: a stale save keeps the
typed text (409 and 422 draw the form again with `data-unsaved`); every write carries the version
its author saw (an item's `hash`; for a create that the path is absent); front ends change the
store only through `noted_core::ops`; every browser action works without a script and a script
only adds a gesture; the CSP; no Node in a Cargo build; the CodeMirror bundle is not rebuilt;
`js/core.js` and `window.noted` are frozen; the TUI does store and process work only through an
`Effect` and a worker; readable damage is never a reason to refuse a write or a transfer; tests
need neither a network nor a terminal. What changes is exactly what §14 lists as unfrozen.

M12 adds six rules of its own, and every package states which of them it can break:

* **R1. `git` runs only on an explicit command or key.** Never from sync, from opening a store,
  from the TUI's start or refresh, from `noted doctor`, from a page draw, or from `noted serve`.
* **R2. The clone is not data of the store.** It is never read by sync, never copied into a
  blob, never mentioned in a journal line; what is stored and synced is the reference and the pin.
* **R3. The address, the reference and the pin are untrusted** (they may arrive through sync from
  a device or a server that is not this person): each is checked by a pure function before it
  reaches `git`, and `git` is told, again, what it may do (§6).
* **R4. `noted` never deletes, resets, cleans or overwrites anything in a clone** except a
  directory it made a moment ago and has not finished (`.new-*`, §5.3). It never runs `git push`,
  `commit`, `merge`, `rebase`, `pull`, `reset`, `clean`, `stash`, `gc` or `config` **with a write**
  (C6 runs `config --local --includes --get-all -z remote.origin.url`, a read of one key, §6.4; R170-5).
* **R5. The pin moves only by an explicit request** (`noted repo update` or `--to COMMIT`, the
  TUI's `u`), never by clone, status, sync or an edit of another key; an edit of the address or
  the branch drops it (§3.4).
* **R6. What the browser shows about a clone is what is stored.** It cannot know whether any
  clone exists, where, at which commit, or whether it is clean; it says so (§11).

## 2. What I tried with git

Lab: `L=target/wp170/lab`. `git --version` is `git version 2.54.0 (Apple Git-157)`. Statuses
below are from commands without a pipe where I give an `rc`; where I piped through `head` the
status shown is not git's and I say "not captured".

### 2.1 What is refused, and how

| # | Command (shortened) | Seen |
|---|---|---|
| E1 | `git clone --upload-pack="touch $L/PWNED #" "$L/src.git" e1a` | **The file `PWNED` was created**: an option that is passed as an option runs a program. So no value of ours may ever be an option. |
| E1 | `git clone -- "--upload-pack=touch $L/PWNED2" e1b` | `fatal: repository '--upload-pack=touch …' does not exist`; no file. With `--` a leading-dash value is a (missing) path. |
| E1 | `git clone --branch "--upload-pack=x" -- "$L/src.git" e1d` | `fatal: Remote branch --upload-pack=x not found in upstream origin`. `--branch=VALUE` and `--branch VALUE` take the value as a name. |
| E1 | `git clone -- "$L/src.git" --` | **It made a directory named `--`.** The destination is ours and never starts with `-`; I removed it. |
| E2 | `git clone -- "ext::sh -c 'touch …'" e2a` | `fatal: transport 'ext' not allowed` (the default) |
| E2 | the same with a gitconfig that has `protocol.allow = always` | **`ext::` ran `sh`** (the shell printed its own syntax error because of my quoting; no marker file was made, but the program ran). A user's config can open `ext::`. |
| E2 | the same, with that gitconfig **and** `GIT_ALLOW_PROTOCOL=http:https:ssh` | `fatal: transport 'ext' not allowed`. **The environment variable beats the config**, so one variable is enough; I add no `-c protocol.*`. |
| E2 | with `GIT_ALLOW_PROTOCOL=http:https:ssh`: `file://…`, `git://127.0.0.1:1/x.git`, `ftp://example.org/x.git`, `foo::bar` | `fatal: transport 'file' not allowed`, and the same sentence for `git`, `ftp` and `foo`. |
| E2h | `git -c protocol.allow=never -c protocol.https.allow=always -c protocol.ssh.allow=always clone -- file://…` | `fatal: transport 'file' not allowed` (also works, so `-c` is the second way; I use the variable only). |
| E3 | `GIT_SSH=fakessh git clone -- git@example.org:group/repo.git` (`fakessh` logs its argv) | ssh got `git@example.org git-upload-pack 'group/repo.git'`. For `ssh://git@example.org/group/repo.git` the path is `'/group/repo.git'`; for `ssh://example.org/~user/repo.git` it is `'~user/repo.git'`; with a port, `-p 2222`. (git first calls `ssh -G -o SendEnv=GIT_PROTOCOL HOST`; the logging wrapper saw that call too.) |
| E3 | `ssh://-oProxyCommand=touch%20x/path` and `-oProxyCommand=touch x:path` | `fatal: strange hostname '-oProxyCommand=touch x' blocked` (git's own check). |
| E3 | `git@-oProxyCommand=x:path` | **Not blocked**: ssh received `git@-oProxyCommand=x`. My address check refuses a host that starts with `-`, a dot or a non-hostname character, so this never gets as far as git. |
| E3 | `GIT_SSH_COMMAND` against `core.sshCommand` | `core.sshCommand` alone ran `fakessh -i /tmp/key`; with both set only the variable's command ran: `GIT_SSH_COMMAND` wins. |

### 2.2 What runs inside a clone, and what stops it

| # | Command | Seen |
|---|---|---|
| E4 | `init.templateDir` with a `post-checkout` hook, `git clone -q -- "$L/src.git" e4a` | **The hook ran** (`HOOK_RAN` was created). |
| E4 | the same with `-c core.hooksPath=/dev/null` | no marker; `.git/hooks` still holds the copied hook, but it is not run. |
| E4 | the same with `--template=` (empty) | no marker, and **no `.git/hooks` directory at all**. I use both: the empty template for the clone, `core.hooksPath=/dev/null` for every command after it. |
| E5 | `git -C e5 config core.fsmonitor "$L/fsm.sh"`, then `git -C e5 status --porcelain` | **`fsm.sh` ran** (`FSM_RAN`); with `git -c core.fsmonitor=false … status` it did not. |
| E5 | `core.hooksPath` set to a directory with `post-checkout` in the clone's own config, then `git switch --detach` | the hook ran (`HK_RAN`); with `-c core.hooksPath=/dev/null` it did not. |
| E5c | `core.sshCommand` in the clone's own config, then `git fetch` | the fetch used it (`-i /tmp/evil` in the logged argv); `GIT_SSH_COMMAND` overrode it. |
| E6 | a repository whose `.gitmodules` has `url = ext::sh -c "touch …"` and `url = --upload-pack=touch x`; `git clone -- host.git` | `done.`; the submodule directory `libsub` was **empty** and nothing ran: **`clone` does not recurse by default**; `warning: ignoring 'submodule.dash.url' which may be interpreted as a command-line option`. |
| E6 | the same with `-c transfer.fsckObjects=true` over `file://` | `error: object …: gitmodulesUrl: disallowed submodule url: --upload-pack=touch x` and `fatal: fsck error in packed object`: **fsck refuses the object**; over a plain path (objects copied, no pack transfer) it printed nothing, so the check is on the pack transfer. I did not recurse (`SUB_PWNED` was never made). |
| E21 | `GIT_ALLOW_PROTOCOL=http:https:ssh GIT_SSH=envssh git -c core.hooksPath=/dev/null -c transfer.fsckObjects=true clone -- git@example.org:g/r.git` | the ssh child saw `GIT_ALLOW_PROTOCOL=http:https:ssh` and `GIT_CONFIG_PARAMETERS='core.hooksPath'='/dev/null' 'transfer.fsckObjects'='true'`: **`-c` options and the variable reach the helpers git starts.** |

### 2.3 What a clone does and what a clone's state looks like

| # | Command | Seen |
|---|---|---|
| E7 | `git status --porcelain=v1 -z --untracked-files=no` clean / after editing `a.txt` | empty / ` M a.txt\0`; an untracked `u.txt` does not appear. |
| E7 | `git symbolic-ref --quiet HEAD` | `refs/heads/main`, rc 0 on a branch; rc 1 when detached (`switch --detach`). |
| E7 | `git for-each-ref --contains=HEAD --count=1 --format=%(refname)` on a detached HEAD | `refs/heads/main` when the commit is on a branch; **empty after a commit made on the detached HEAD** (the commit is on no ref): that is the state in which leaving HEAD loses work. |
| E7 | `git switch --detach -- COMMIT` with an edited, conflicting `a.txt` | `error: Your local changes to the following files would be overwritten by checkout` (refuses); **with a non-conflicting edit it succeeds and carries the edit along** (so `noted` tests "clean" itself and never relies on this). |
| X2 | `git status --porcelain=v2 --branch -z --untracked-files=no --ignore-submodules=all` | clean and detached: `# branch.oid 8c04e59…\0# branch.head (detached)\0`; on a branch it adds `# branch.upstream origin/main\0# branch.ab +0 -0\0`; edited: a line `1 .M N... 100644 100644 100644 HASH HASH a.txt\0`. One call answers commit, branch and dirty. |
| X3 | `git merge-base --is-ancestor A B`; `git cat-file -e` and `git rev-parse --verify --quiet --end-of-options COMMIT^{commit}` | `merge-base` rc 1 for "not an ancestor", `rev-parse` rc 1 for an absent commit and rc 0 plus the id for a present one (Y1); `cat-file -e` on an absent id printed `Not a valid object name` (I use `rev-parse`). |
| Y1 | `git fetch -q --no-tags -- origin nope`; then `rev-parse FETCH_HEAD^{commit}`; `git switch --detach -- 1111…` | fetch rc 128, `fatal: couldn't find remote ref nope`; **`FETCH_HEAD` is emptied by the failed fetch** (`rev-parse` rc 1), so a failed fetch never leaves an older answer; switch to an absent commit rc 128. |
| X1 | `git fetch -q --no-recurse-submodules --no-tags --force -- origin REF` for REF in `HEAD`, `main`, `feature`, `v1` | one line in `.git/FETCH_HEAD` each; `rev-parse --verify --end-of-options FETCH_HEAD^{commit}` gives the remote's tip. **After the remote moved the tag `v1` and its default branch, `FETCH_HEAD` followed both** (the local tag `v1` did not move without `--tags --force`: E12). |
| Z1 | `git remote remove origin`, then `git fetch -q … -- "file://$L/src.git" feature` and `-- … HEAD` | works without any remote named `origin`; `FETCH_HEAD` resolves. So the update can name **the address** and does not depend on the clone's remote. |
| E10 | `git clone --branch=feature -- …`, `--branch=v1`, `--branch=nope` | HEAD on `feature`; for the tag `v1` **detached at the tag's commit**; for `nope` `fatal: Remote branch nope not found in upstream origin`, rc 128, and **no directory was left** (`ls e10c`: no such file). |
| E9 | `git clone` into an existing non-empty directory / an empty one | `fatal: destination path 'e9' already exists and is not an empty directory.` / succeeds. I clone only into a fresh `.new-*` name. |
| X4 | `mv x1 x1m; git -C x1m status` | works and `remote.origin.url` is unchanged: **a clone can be renamed into place.** |
| E18 | `~/.gitconfig` with `url."file://$L/".insteadOf = https://example.org/test/`, `git clone -- https://example.org/test/src.git` | works; `remote.origin.url` is the address **as typed**; with `GIT_ALLOW_PROTOCOL=http:https:ssh` the rewritten `file://` is refused (`transport 'file' not allowed`). This is how the real-git tests clone a local repository without opening `file://` to users (§12). |
| E19 | `git clone -- owner/repo` | `fatal: repository 'owner/repo' does not exist`: git takes it as a local path, so **`OWNER/REPO` must be expanded by us** before it reaches git. |
| E13/Y4 | `git -C emptydir rev-parse --show-toplevel` and `git status` in a directory with no `.git`, inside a repository | **it answered for the enclosing repository** (`bcb8cb4…`, this worktree); with `GIT_CEILING_DIRECTORIES` set to the parent it says `fatal: not a git repository`. `--git-dir=… --work-tree=…` refused a missing `.git`. A store that is itself a git repository (its `.gitignore` names `.noted/`) would otherwise be mistaken for a clone whose `.git` was deleted. |
| E16 | `stat` of `.git/index` around `git status`, with and without `GIT_OPTIONAL_LOCKS=0` | `status` refreshed the index (mtime moved by a second); with `GIT_OPTIONAL_LOCKS=0` it did not. Read-only commands use the variable. |

### 2.4 Prompts, output, progress and killing

| # | Command | Seen |
|---|---|---|
| E15 | `git -c credential.helper= credential fill` with `GIT_TERMINAL_PROMPT=0` | `fatal: could not read Username for 'https://example.org': terminal prompts disabled`. |
| E15 | the same with `GIT_ASKPASS` set to a script (and `GIT_TERMINAL_PROMPT=0`) | **the script ran** and answered. With `GIT_ASKPASS=` (empty) and `SSH_ASKPASS` set, no script ran. So `GIT_TERMINAL_PROMPT=0` alone does not stop an askpass program; **`GIT_ASKPASS` must be set to the empty string** too. |
| E8 | `git clone file://…` with stderr a pipe, without and with `--progress` | without: one line `Cloning into 'e8a'...`; with `--progress`: `\r`-separated `remote: Counting objects: 11% (1/9)` lines. So a runner that captures stderr passes `--progress`. |
| Y3 | an `--upload-pack` wrapper that prints `ESC[31m … ESC]0;title BEL` to stderr | git forwarded stderr **byte for byte** (`033 [ 3 1 m … 033 ] 0 ; t i t l e \a`). |
| Z2 | push to a bare repository whose `pre-receive` hook prints `ESC[31mred ESC[0m ESC]0;title BEL end` (the sideband the fetch side also uses), stderr a pipe | the `remote:` line reached stderr with **both the colour sequence and the title-setting OSC unchanged**. Git 2.54 (Apple) did not mask them in a pipe. `noted` cleans every line itself (§6.7). |
| E17 | `git clone --upload-pack=slowpack` (sleeps 20 s) started with `setpgid(0,0)` by `perl`, then `kill -TERM -- -PGID`, then the same with `-KILL` | the group held `git clone`, `/bin/sh slowpack` and `sleep 20`; after `TERM` to the group no member was left and **the destination directory did not exist**; after `KILL` no member was left and **the destination directory `e17-KILL` was left behind**. So a cancelled clone is cleaned by us (§5.3), and a kill must go to the group. |
| E14 | `--filter=blob:none` and `--depth 1` over `file://` | with the filter and no `uploadpack.allowFilter` git said `warning: filtering not recognized by server, ignoring`, yet `remote.origin.partialclonefilter` was `blob:none` and `rev-list --missing=print` listed 0 missing (the server sent everything); with `--depth 1`: `rev-list --count HEAD` 1, `is-shallow-repository` true, and **an older commit (`v1`'s) was not in the clone** (`cat-file`: `Not a valid object name`). |

### 2.5 What I could not try, and say so

* Any real network transport: HTTPS, SSH, `http.lowSpeedLimit`, redirects (that git limits a redirect
  to `http` and `https` is from git's source as I remember it, **not tried**), certificate failures.
* How a real `ssh` behaves under `-o BatchMode=yes`, `ServerAliveInterval` and `ConnectTimeout`,
  and that it prompts on `/dev/tty` and not on stderr (OpenSSH's documented behaviour, **not
  tried**); how `ssh` reports an unknown host key without a terminal.
* `gh repo clone` (it calls the GitHub API; it passes git flags after `--`; I read its `--help`
  only). Everything said of `gh` in §6.2 is from that help text and not from a run.
* Credential helpers (`osxkeychain`, `gh auth git-credential`), `maintenance.auto`, `gc.auto`
  (named from the git documentation, **not tried**; `-c gc.auto=0 -c maintenance.auto=false` I only
  saw accepted without error: X6).
* **git-lfs and `.lfsconfig` (D-1, fix round 1).** The first version said "not tried". With
  git-lfs 3.8.1, `GIT_LFS_SKIP_SMUDGE=1` kept **C1** from contacting the `lfs.url` of the
  repository's `.lfsconfig` (§6.5); **C4 with git-lfs was not tried**, nor a repository whose own
  config has `lfs.*` keys, nor `git lfs` commands (`noted` never runs them).
* **The cost of the store's watcher on Linux (D-2).** §5.1a is read from the source of notify 8.2.2
  (inotify: one watch per directory), **not measured**: the lab is macOS, which has FSEvents and no
  inotify. The Linux-only test of §12 is written and has not been run.
* **A one-letter scp host (D-3).** `c:repo` passes the host grammar of §6.2 (a letter is a host).
  On Windows git reads `c:repo` as a path on drive `c`, which `GIT_ALLOW_PROTOCOL` would refuse as
  `file`; **not run**. **Windows is not a target of M12** (macOS and Linux only: the supervisor of §6.8 uses process
  groups and signals, and the lock of §5.3 is `flock`), so nothing here is designed for it.
* Any git other than 2.54.0, and any Linux git (the lab is macOS).
* Symlinks and device names inside a hostile repository (git's own `verify_path` and
  `core.protect*`).


## 3. The stored form (D48)

### 3.1 The keys

A resource is a link, a file or a repository (D48 replaces D43's "link or file"). A repository
resource carries three keys of `[[resources]]`, written after `file` and before `title`:

| Key | Value | Meaning | Written by |
|---|---|---|---|
| `git` | string, the address **as typed** (ends trimmed), **without** the `#BRANCH` | where the repository is: one of the four forms of §6.2 | `add_repository`, `edit_repository` |
| `git_ref` | string, optional | the branch or tag that the reference follows; absent = the repository's default branch | the same |
| `git_pin` | string, optional | the commit the reference is pinned to: 40 (or, for a SHA-256 repository, 64) lower-case hexadecimal digits | `pin_repository` (D53), and `edit_repository` when it clears it |

`#BRANCH` is **input syntax, not stored syntax**: `RepoInput::parse` splits at the first `#`,
checks both parts, and stores two keys. The CLI's `noted repo add ITEM 'git@example.org:g/r.git#dev'`,
the TUI's prompt and the browser's one address field all accept it; the browser also has a field
of its own for the branch, and a `#` in the address field together with a filled branch field
that differs is a 422 "two branches given". *Why two keys:* an edit of the branch must not look
like an edit of the address to the merge, and the browser and the TUI edit them in two fields;
*rejected:* one key with the fragment inside (then a re-pin or a branch edit rewrites the address,
and the merge sees one scalar), and a nested table `[resources.git]` (the writer and the reader
of `item.rs` know flat keys beside `file` and `archive`; a table would need a third path in
`read_resource` and `Item::resource` for nothing).

**Dropped from M11:** `git_path` and `git_web`. A folder inside the repository is not something
a clone needs (`noted` clones the whole repository); a web address is derivable for the
`OWNER/REPO` form and is otherwise one more key for a person to keep right. An older key of
that name in a hand-edited file survives in `extra` (nothing reads it).

### 3.2 An example

The block below is read by a test of `noted-core` that WP-172b writes (it finds the block by the
line before it, which must stay unique in `DESIGN.md`); `DESIGN.md` §4.2 holds the block.

```text
[[resources]]
id = "r4m7qa"
git = "git@example.org:team/noted_rs.git"
git_ref = "main"
git_pin = "4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4"
title = "noted source"
note = "the design is in docs/"
```

### 3.3 Rules

1. **One of three.** A resource has exactly one of `url`, `file` and `git`. The reader fails
   (`FormatError::Field`) when it has none (`read_resource`, `item.rs:736-755`, today refuses a
   missing `url` unless `file` is present; `git` joins `file` there). More than one is a problem
   of `Item::validate`, first class (`resources[n].git`: "a resource is a link, a file or a
   repository"). `Resource::kind()` decides: `file`, else `git`, else link. **A repository is a
   resource that has `git`** (R170-9): `git_ref` and `git_pin` are read as the repository's only
   when `git` is present; on a resource without it they are **unknown keys** and stay in `extra`,
   exactly as a v1.1 or v1.2 reader treats them (`item.rs:736-755`).
2. **`Item::validate` checks only the shape**, as it does for `file` (`item.rs:296-312`): the
   two problems of the first class are (a) two or more of `url`, `file`, `git`; (b) `archive` or
   `archived_at` on a repository. (The first version had a third, `git_ref` or `git_pin` with no
   `git`: R170-9 removed it, §3.3 rule 6.) **It does not
   check the address, the reference or the pin**: `repository::check_address`, `check_ref` and
   `check_pin` (a pure module of `noted-core`, §8) do, and the ops call them on what they write
   (writing is strict, D21). A stored value that fails its check is a **diagnostic of the second
   class**: `noted doctor` lists it as `resources[n].git` with the sentence of the check, every
   front end shows the value as text with "this address fails its check" and offers neither a
   copy of a command nor `clone`, and nothing refuses a write, a transfer or a merge because of
   it. An item with such a value can have its title or note edited, and is written back byte for
   byte. (A link is different on purpose: a bad `url` is a problem of `validate`, so it refuses
   writes today and still does.)
3. **The key `git` is stored as typed** (ends trimmed, nothing else changed): it is what `git
   clone` takes and an encoded address is another address. It is not put through
   `item::address_as_pasted`, which a link's `url` goes through.
4. **Unknown keys** of a repository resource survive in `extra`, in both versions.
5. **`git_pin` has no meaning without a clone on this device and does not need one**: a device
   that has no clone, or no `git`, reads, shows, merges, edits and syncs the three keys exactly as
   it does a link's `url`. Nothing in the format refers to this device.
6. **A `git_ref` or `git_pin` on a resource that has no `git` is not a repository key (R170-9).**
   Today (v1.1, v1.2) it is an unknown key of a link or a file and sits in `extra`: **lab, the
   build of this branch before M12** (`target/debug/noted`, a copy of `store-basic` whose link
   `j2v6ys` had `git_ref = "x"` and a `git_pin`): `noted doctor` said `schema 1` and `no problems
   found`, `show` listed the link, and `todo note` on that item (a write) kept both keys, moved
   after the known keys in key order (`git_pin`, then `git_ref`), and the store stayed schema 1. If M12
   made such a key level 3 and a problem of `validate`, bytes that were readable and writable would
   become a refusal (sync stops until `doctor --fix` raises the store to 3 and locks the older
   builds out; every write and push of the item is refused), against "a diagnostic that v1.1 gave
   stays a diagnostic, a new one is not a refusal" (AGENTS.md "Stored data"). So: **level 3 is
   "the resource has `git`"** (`Item::needs_schema_3`); the reader leaves the two keys in `extra`
   when `git` is absent; `validate` does not look at them (no stored bytes give a `Resource` with
   `git_ref` and no `git`, and no op builds one); a write keeps them as it does today;
   `Item::needs_schema_3` is false and the store is not raised. **`noted doctor` lists it as a
   problem of the second class** (§9: `items/….md: resources[0].git_ref: a repository key on a
   resource that has no git; it is kept and not used`), found by a scan of `resource.extra` for the
   two names in `cmd/doctor.rs`, with no new public item; nothing refuses a write, a transfer or a
   merge because of it. *Not tried:* the merge of two sides that differ in such a key (it is the
   merge of any unknown key of a resource, as today).

### 3.4 Who writes which key, and with which version

All three writes are ops of `noted_core::ops` (§8), each with `expect: Expect::Hash(h)`, `h` the
hash of the item as the author saw it (D9):

* `add_repository(store, item, NewRepository { input, title, note }, expect, actor)`: appends
  the resource with `git` and `git_ref` and **no pin**; a `git_pin` in the input is refused.
* `edit_repository(store, item, rid, RepositoryPatch { address, git_ref, title, note }, expect,
  actor)`: a `None` field is left as it is. **When the address or the reference changes, the pin
  is dropped in the same write** (a pin names a commit of the old reference; R5). An unchanged
  value is no change (no write, as `edit_resource`).
* `pin_repository(store, item, rid, PinChange, expect, actor)` with `PinChange { address,
  git_ref, pin }`, `pin: Some(commit)` to set and `None` to clear: the only way to write `git_pin`. It checks that the resource exists,
  is a repository, and that the address and the reference **are still the ones the caller names**
  (`PinChange` carries them: `{ address, git_ref, pin }`), so a pin read from a clone of the old
  address cannot be written under a new address. Callers: `noted-git::actions` (after `git`
  answered, §8.3), the CLI's `--to`, the TUI's job. **The browser has no way to write a pin**
  (R6: it cannot know a commit exists).

`remove_resource` (`ops.rs:1357`) removes a repository like any resource; the clone stays (§7.4).

*Why the pin is written by a separate op after `git` has answered and not by `edit_repository`:* the
pin is the result of a process that took minutes and ran outside the store's lock; one op, one
write, one version check at the end says exactly "the item is still what I read before I
started". *Rejected:* an op that takes a runner and runs `git` inside `ops` (then `noted-core` runs
processes, the server crate links the code that does, and tests of every op need a fake).

### 3.5 Merge

`merge_resource` (`merge/item.rs:242`) matches resources by `id`. The three keys merge **as one
value**, a triple `(git, git_ref, git_pin)` compared and merged with the scalar rule of
`Fields::scalar` (`merge/mod.rs:300-311`): equal, or base equals local, then remote; base equals
remote, then local; else a conflict and the remote's triple wins, recorded as for any scalar.
`title` and `note` merge on their own, as today. *Why a unit:* if one device re-pins (`git_pin`
moves) while another changes the branch, a key-by-key merge produces a pin that belongs to the
old branch, a pair that nobody wrote. As a unit that case is a conflict; it is rare, and the
losing side's triple is in the conflict record, from which `noted repo update` re-pins in one
command. `same_resource` (`merge/item.rs:196`) compares the triple. A merge whose result has two
of `url`, `file`, `git`, or none, is unmergeable and both copies are kept (the rule of `file`,
`DESIGN.md` §4.7 (d)); that is the safety net for a whole-file edit that changed a resource's kind.

### 3.6 Limits (`noted_core::limits`)

| Constant | Value | For |
|---|---|---|
| `MAX_GIT_ADDRESS_BYTES` | 512 | the stored `git` (an HTTPS address with a deep path is under 200) |
| `MAX_GIT_REF_BYTES` | 200 | `git_ref` |
| `GIT_CLONE_TIMEOUT` | 30 minutes | a clone in batch mode |
| `GIT_FETCH_TIMEOUT` | 10 minutes | a fetch in batch mode |
| `GIT_LOCAL_TIMEOUT` | 30 seconds | every command that does not use the network |
| `GIT_STOP_GRACE` | 3 seconds | between the `TERM` and the `KILL` |
| `GIT_POLL` | 100 milliseconds | the supervisor's tick |
| `GIT_MAX_OUTPUT_BYTES` | 256 KiB | kept of one command's output; more on standard output is an error (`GitError::Io`) except for C5, which returns the first 256 KiB, the last lines of standard error are kept |
| `GIT_MESSAGE_LINES` | 12 | lines of git's text shown in an error |
| `CLONE_MAX_BYTES` | 2 GiB | the size at which a running clone is stopped (§6.8) |
| `CLONE_MAX_SIZE_CEILING` | 64 GiB | the most `--max-size` may raise `CLONE_MAX_BYTES` to |
| `CLONE_MIN_FREE_BYTES` | 512 MiB | free space needed to start a clone |

*Why these:* the owner's repositories are code; the ceilings are there for a mistaken or hostile
address, not for the kernel's repository; `--max-size` (§9) raises the ceiling for one command.
Every one is in `limits` so that a test sets none of them by hand.

## 4. Schema 3 (D50)

### 4.1 The decision, and the one it rejects

**Schema 3, raised in place by the first write of a repository, by the mechanism of schema 2.** A
store is schema 3 exactly when a doc that needs schema 3 was written into it (D37, §4.7): an op
that writes a repository into a schema 1 or 2 store raises `noted.toml` to 3 in the same batch.
Stores that never get a repository stay at 1 or 2 and every build, old or new, keeps working on
them; a store at 3 is refused by every build that does not know 3, at open and at the first
request, with a plain sentence. **Migration is the raise, and it is one change of one number**: a
schema 1 or 2 store loses nothing and needs no step of its own (a store at 2 is not touched by an
M12 build that adds no repository).

*Rejected: (b), the keys as schema 2 content with an order of upgrade* (the plan of M11, Q31's
default, `DESIGN.md` §4.7 "Git resources (M11, D48)" (c)). It needs no change of the schema
machinery, and it is the cheaper one by about one package (WP-171, 6 hours). I reject it for
what an older build does, which the owner's setup makes concrete (an older preview and an older
`noted serve` run over real stores today): **an older build opens the store and then meets one
item it cannot read**, "sync stops at that item in both directions, in every round" (§4.7 (c)): a
server answers the client's PUT 422 and `noted-sync` turns a 422 into the error of the whole round
(`engine.rs`, `push`), so the later items and every events document wait, and an older client
refuses the item in its pull before it sends anything. That is a half-working store whose
state is spread over three builds, with the item named in a parse error, and it lasts as long as
the older build runs. With (a) the same older build refuses once and says why, before it reads
or writes anything: no half state. The owner asked for no machinery that keeps older builds
syncing; (b) is that machinery by accident. *Also rejected:* a link resource with extra keys
(an older build keeps `git_*` in `extra`, but an SSH or `OWNER/REPO` address is not an `http(s)`
`url`, so the item is invalid to the older build, and a link whose `url` is not the thing to open
would be a lie in every older front end).

### 4.2 What changes in the code (the sites I found; WP-171 owns them)

The schema machinery is written for two levels. Read:

* `config.rs:20-22`: `SCHEMA = 2`, `MIN_SCHEMA = 1`. M12 sets `SCHEMA = 3`; `MIN_SCHEMA` stays 1.
* `store/mod.rs:839-879` `required_schema(path, bytes) -> u32` returns `MIN_SCHEMA` or `SCHEMA`
  by `needs_two`. It becomes a function of **levels**: 1, 2 or 3. For an item, level 3 when
  `Item::needs_schema_3` (a resource with `git`, R170-9); the front-matter pre-filter gains the
  substring `git`, with the authoritative `Item::parse` behind it (the cost: one parse of each
  item whose front matter contains `git`, which `needs_schema_2`'s pre-filter already pays for `file`).
* `ops/schema.rs`: `raised(bytes)` sets `schema` to the constant `SCHEMA`, `plan_raise` raises
  when a doc `required_schema == SCHEMA`; `ops.rs:480-504` `commit` calls it before
  `apply_batch`. They become "raise to the highest level any doc of the batch needs, when that
  is above the store's"; `raise_schema` (`doctor --fix`) raises to the highest level any doc of
  the store needs.
* `store/mod.rs:882-942` `check_schema` and `inconsistent_docs`: `inconsistent_docs` runs when
  `schema < SCHEMA` and compares each doc's level with the store's.
* `store/mod.rs:794-803` `parse_config` and the text at `:142`: a schema outside
  `MIN_SCHEMA..=SCHEMA` is `StoreError::Schema`; the sentence becomes "supports schemas 1 to 3"
  (built from the constants, not typed).
* `noted-sync/src/engine.rs`: `check_info` (`:290-314`) and `check_capacity` already use the
  constants and `Info.max_schema` (`proto.rs:34`); the sites that say `> MIN_SCHEMA` and
  `local_schema < SCHEMA` for the blob collection and the push (`:1195-1230`, `:171-187`, `:214`,
  `:235`, `:245`, `:794`, `:831`, `:1117-1161`, `conflicts.rs:238`) become "needs more than the
  store declares". **Two variants gain fields** (the only declaration change of WP-171):
  `StoreError::NeedsSchema { path, needs, states }` (`store/mod.rs:105`, raised at `:908`,
  `conflicts.rs:244`) and `SyncError::Inconsistent { path, needs, server }` (`engine.rs:106`,
  raised at `:329,:357,:779,:811,:1206,:1276`, `clone.rs:33`). Their messages are built from the
  fields and are **the same bytes as today for a level 2 doc** (`PATH needs schema 2 and noted.toml
  states 1`; `PATH needs schema 2; run noted doctor --fix on the local store`), so no test of text
  changes. The destructuring patterns that name `{ path }` or `{ path, server }` gain `..`, a
  mechanical change whose invariant is the same (the refused path): `noted-core/src/ops.rs:1687`,
  `noted-core/tests/schema.rs:255,624`, `noted-sync/tests/sync.rs:988,1743`,
  `noted-sync/tests/files.rs:455,525-526`, `noted-sync/tests/schema.rs:231`,
  `noted-sync/src/engine/checkpoint.rs:830,834,922,926,1082,1115`. `doctor.rs:165` writes its own
  text from the level of the doc (`PATH needs schema 3 and noted.toml says 2`; the level-2 text is
  unchanged, and `v12_commands.rs:315` stays true).
* `noted-server/src/api.rs:25-59` `require_schema` compares the store's schema with the header
  and already works for 3; a server of M12 answers `max_schema: 3`.
* `crates/noted/src/main.rs:66-71` `schema_notice` (the notice of §6 "Schema notice", Q10): it
  prints `noted: the store is now schema 2; noted 1.1 can no longer open it` when the schema was
  1 and is now 2 (two tests assert that line: `tests/v12_commands.rs:10`, `main.rs:328`, and stay
  true). It gains a second line for the rise to 3, from 1 or from 2: `noted: the store is now
  schema 3; versions of noted before this one can no longer open it` (WP-176 writes it with the
  command that first raises; it is the only notice any command prints for 3).
* The README's upgrade text (WP-179), and **the present tests that name 2 as the maximum**, found by
  `grep` (WP-171 runs the grep again and the whole suite, and reports every test it changes
  with the old and the new invariant): `noted-core/tests/schema.rs:105-108` and
  `tests/item_format.rs:130-142` (they write `schema = 3` and expect the refusal `supports schemas
  1 and 2`: 3 is valid now, so they write 4, and the sentence is the one built from the
  constants, `supports schemas 1 to 3`; the invariant, a schema above the maximum is refused whole with a plain
  sentence, is the same); `noted-sync/tests/transport.rs:238` (a fake server that answers `schema: 3` must
  be `Unsupported`: it answers 4); `noted-core/src/ops.rs:1644` already compares with the constant (its assertion is now the literal 2, WP-171);
  `noted-sync/src/engine.rs:1435` `info_accepts_only_supported_actual_store_schemas` (`[1, 2]`
  accepted, `[0, 3]` refused with `supported: 2`: it becomes `[1, 2, 3]`, `[0, 4]` and `3`);
  `noted-sync/tests/sync.rs:766` and `noted-server/tests/sync_api.rs:76,161`
  (`(info.schema, info.max_schema)` `(2, 2)`, `(1, 2)`: the second number is 3 now);
  `noted-sync/tests/schema.rs:188` (a fake server that states `"max_schema": 2`: it is a server
  that is older than the client now, and the test says which case it shows) and `:501,:643`
  (the v1.1 case, `NOTED_V11`, unchanged). Tests that raise a store by
  `replace("schema = 1", "schema = 2")` stay true: 2 is a valid schema.

WP-171 ends with no level-3 content in the code (the classifier knows no key yet): nothing
changes for a present store, and the tests raise a store to 3 by editing its `noted.toml` and
check open, sync and `doctor`; WP-172b and WP-173 then give level 3 its content. **After
WP-171 a schema 4 is a constant and a line of the classifier**; that is the technical debt the
owner does not want, paid once.

### 4.3 What an older build does (and one M12 build does with an older server)

An "older build" is any build before WP-171's. The messages are the code's today; where I
quote one I read it at the line named.

| Situation | What happens |
|---|---|
| **Open**, store at 3 | `Store::open` parses `noted.toml` first: `parse_config` (`store/mod.rs:794-803`) gives `StoreError::Schema { found: 3 }`, printed `the store has schema 3; this version of noted supports schemas 1 and 2` (`store/mod.rs:142`). Nothing is read or written. Every command refuses, `noted serve` too. |
| **Open**, store at 1 or 2 | unchanged; an M12 build writes nothing new until a repository is added. |
| **Older client**, `noted sync` against an M12 server whose store is 3 | every `/api/v1` request carries `Noted-Schema` (`remote.rs:156`: the client's own `SCHEMA`, 2) and `require_schema` (`api.rs:25-59`; `/info` is under it, `app.rs:467,548`) answers a value below the store's schema with `400 schema_required` before anything else; the client prints `the server answered 400: this store has schema 3; update noted to sync it` (`RemoteError::Rejected`, `remote.rs:61`). Nothing is transferred; the cursor and the base do not move. A v1.1 client sends no header, counts as 1, and gets the same answer. (`check_info`'s own sentence `the server uses schema 3; …` is reached only by a client whose header already says 3, so by no build before this one.) |
| **M12 client** whose local store is 3, against an **older server** | `check_capacity(3, info.max_schema)` (`engine.rs`): printed `the local store has schema 3; the server supports up to 2; update the server`. Before any transfer. (A server too old to send `max_schema` counts as 1.) |
| **M12 client**, local store at 2, older server whose store is 2 | syncs, as today. It stops syncing exactly when a repository is first added on the client's side. |
| **An older process that is already running** on a store that an M12 build then raises (an older `noted serve`, an old TUI left open) | **nothing fences it**; the rule is an order, for people, as Q10's is: stop every older process on the store before the first repository is added. If it is not stopped, the older process reads `noted.toml` with `schema = 3` and the item with `git` and no `url` as damage (§4.7 (c) says what an unreadable item does), and it can overwrite files that it did read with bytes it can write. Say so in the README. |
| **`noted doctor`** (M12) on a store whose docs need 3 and whose `noted.toml` says 2 | the existing inconsistent-store line, now with the level: `items/….md needs schema 3; run noted doctor --fix`; `--fix` raises (`raise_schema`). It happens only after a hand edit, a restore or a pull of a doc from a peer that raised (the pull installs `noted.toml` first, §7.2). |

### 4.4 The README sentence and the preview's message

README "Upgrading to schema 3" (WP-179), three sentences: *Adding the first repository to a
store raises that store to schema 3, once and for good; builds before this one then refuse it
with `the store has schema 3; this version of noted supports schemas 1 and 2`. Update every
`noted serve` and every device that syncs with the store first, stop any older `noted` process on
it, and copy the store directory (it is plain files) before you add the first repository if you
may want the old state back; there is no downgrade.* The message that hands over **preview 1**
(the first build that can add a repository) says exactly this, names the one command that does
it (`noted repo add`), and says what is *not* raised by running the preview: opening a store,
syncing, `noted doctor`, and every command but `noted repo add` and the browser's and TUI's
"add repository". **There is no downgrade command and none is planned**: a store raised to 3 can
go back to 2 only by removing every repository (`noted unlink`) and editing `schema` by hand,
which `doctor` would accept as consistent; the design does not promise it.

## 5. Where a clone lives (D51)

### 5.1 Decision

`STORE/.noted/repos/ITEMID-RID/`, with `ITEMID` the item's ULID (26 characters, `[0-9A-HJKMNP-TV-Z]`)
and `RID` the resource's six-character short id (`id::is_short_id`, `id.rs:89`). The name is built
from those two values **after both pass their checks**, never from the address, the title or
the branch: it contains no separator, no dot at the start and no character that a shell, a
terminal or another program could read as anything else. Two resources of one repository (two
items, or two in one item) have two clones; that costs disk and buys independence (one is on a
branch of the user's making, the other is not), and the user can point both at one directory
by symlink if they want.

*Why under `.noted/`:* it is the device's own directory (`DESIGN.md` §4.1: `draft-*/`, `local.toml`,
`credentials.toml`, `index.json` are all there), it is already in the store's `.gitignore`, it
travels with the store when the folder is moved, and reconcile does not look into it
(`reconcile.rs` hashes docs and writes `.noted/index.json`). Sync walks docs from the index and not
the directory, so nothing in `.noted/repos/` is ever pushed (R2). **The store's watcher did look
into it** (the first version of this section said it did not: that was true of the filter and not
of the watches), and §5.1a changes it. *Rejected:* **the user's data directory** (`~/Library/Application Support/noted/repos/STOREID/…`
on macOS: a path with a space, far from the store, and a second place to find after the store is
moved; its one advantage is that a store kept in a folder that a cloud-sync tool copies (Dropbox,
iCloud, Syncthing) would not have its clones copied: **that is Q44, with default `.noted/repos`**);
**beside the store** (a sibling of the store directory: the store does not own it and a user
sees "noted" files there); **a name from the address or the title** (a hostile or surprising
name, and two resources of one address collide); **a hash of the address** (two resources of
one repository collide, and it says nothing to a person).

A user who wants the clones on another disk makes `.noted/repos` a symlink: the runner checks
that the **final component** `ITEMID-RID` is a real directory (`symlink_metadata`), not that
`.noted/repos` is not a link.

### 5.1a The store's watcher does not watch `.noted/` (R170-3; Q51)

**What it does today.** `Store::subscribe` (`store/mod.rs:638-648`; `noted serve`, `app.rs:161`, and
`noted tui`, `app.rs:1242`, call it) starts `store/watch.rs`, which gives one `notify` watcher the
store root with `RecursiveMode::Recursive` (`watch.rs:23-50`). Only the callback filters by path
(`noted.toml`, `items/`, `workflows/`, `blobs/` and the root itself start a scan). That is free on
macOS, where FSEvents is one stream for the tree and notify drops the events itself
(`notify-8.2.2/src/fsevent.rs:540-584`), and **not free on Linux**: the inotify backend walks the
tree when the watch is set and adds **one watch per directory** (`inotify.rs:402-420`), and it adds a
watch for every directory that is made under a recursive watch afterwards (`inotify.rs:61-77`). A
clone of a large repository is thousands of directories: thousands of watches, walked at every start
of the TUI and of the server, against `fs.inotify.max_user_watches`; when the limit is hit the watch
fails (`ErrorKind::MaxFilesWatch`, `inotify.rs:390`, `:451-453`) and the store falls back to scans
every 200 ms (`watch.rs:55-63`), so a clone could turn live refresh into polling without a word.
*Read in the source, not measured: the lab is macOS, which has no inotify and no `/proc`.*

**What it does after WP-174a** (the choice; Q51 can overrule it). The watcher watches exactly:

1. the **store root, not recursively**: `noted.toml` changes, and the creation, removal or rename of
   `items/`, `workflows/`, `blobs/` and `.noted/` are seen;
2. each of **`items/`, `workflows/` and `blobs/`, recursively, when it exists and is a directory**
   (a symlink is not followed, as `with_follow_symlinks(false)` already says);
3. **nothing under `.noted/`**, nor any other directory of the root.

So the number of inotify watches is one plus the directories of those three, **whatever number of
clones the store has**. What counts as an event is unchanged: the callback keeps today's rule
(`needs_scan`: an error, `need_rescan`, or a non-access event on the root, `noted.toml` or a path
under the three directories). Nothing a user sees changes, except that a change under `.noted/`,
which the filter dropped already, is no longer delivered at all.

*How it is written* (WP-174a; all private, no public item changes, `Store::subscribe` and
`watch::start` keep their signatures): `watch_plan(root, is_dir) -> Vec<(PathBuf, RecursiveMode)>`
is a pure function (the root with `NonRecursive`, then each of `items`, `workflows`, `blobs` with
`Recursive` in that order when `is_dir` says so; it asks about those three names and nothing else);
`needs_scan(root, paths) -> bool` is the callback's rule, moved out unchanged; and `run` asks for
the plan again **after every scan** and watches what is new (a `workflows/` made after the start),
which the 5-second rescan already covers in the meantime. A `watch` that fails sends the store to
periodic scans as today. *Not tried:* inotify itself (no Linux here: the Linux-only test of §12
counts the watches of the process in `/proc/self/fdinfo` and is written, and is run where Linux is),
and a store on a network file system (no events there either way).

**The cost, for Q44 and Q51.** The change is about 1 hour of WP-174a (§15), because the file is a
`noted-core` file that M9's freeze closed: it is **lifted** item by item (§14). The other answer to
Q51 is to leave the watcher alone and accept the Linux cost, and then Q44's default should be the
user-data directory (outside the root, so no watch at all), which costs about 2 hours in WP-175 and
WP-176. The default keeps the clone beside the store and fixes the watcher, because the watcher
watching `.noted/` is wrong whatever lives there (`index.json` is rewritten on every scan).

### 5.2 Finding it

* `noted repo path ITEM [RID]` prints the directory, and only that, so `cd "$(noted repo path …)"`
  works. It prints the path whether or not the clone exists, and exits 1 with
  `no clone on this device (noted repo clone …)` when it does not (so a script can test it).
* The TUI's `p` in the Resources panel copies the path with OSC 52 (`Effect::Copy`, `app.rs:681`;
  `term::osc52`, `term.rs:116`) and says `copied: …/repos/01J…-r4m7qa`.
* `noted doctor` lists the directories of `.noted/repos/` that no resource names (§7.4).
* The browser **cannot** say where a clone is (R6); it shows the command that makes one (§11).

### 5.3 Making it, and not leaving half of it

A clone is made in a sibling directory `.noted/repos/.new-ITEMID-RID`,
never in the final name, and **renamed** into `ITEMID-RID` when git has finished and the checkout
has been moved to the pin (X4: a renamed clone works; `rename` of a directory is atomic and
fails if the target exists). Rules:

1. The `.noted/repos` directory is created on first use with `create_dir_all`; the final
   directory must not exist (an existing one is `noted repo clone`'s other case: bring it to the
   pin, §7.2).
2. A per-clone lock: `.noted/repos/.lock-ITEMID-RID`, an advisory `flock` taken without waiting
   (the helper of `store/fsio.rs:260-279`, with another path); a second process gets
   `another noted process is working on this clone`. The store's own lock (`.noted/lock`) is not
   held while git runs: it is for writes of a moment.
3. **On any failure, a cancel or a timeout the runner removes `.new-ITEMID-RID`** with
   `remove_dir_all`, because it made it a moment ago and nobody has put anything in it
   (E17 showed that a `KILL` leaves the destination behind). This is the only deletion of R4. A
   directory named `.new-*` found at start (a crash) is listed by `doctor`, and removed by the
   next clone of the same resource, after checking that it is a directory under `.noted/repos`.
4. The pin write comes **after** the rename (§8.3): the clone exists, so a stale write costs only
   a repeat of `noted repo clone`, which finds the clone and pins.

### 5.4 Space

Before a clone: free space on the volume of `.noted/repos` (`rustix::fs::statvfs`, read in rustix 1.1.4 `src/fs/abs.rs:288`, not run; `rustix` is in
`[workspace.dependencies]` with `fs`) must be at least `CLONE_MIN_FREE_BYTES`, else
`not enough free space for a clone (512 MiB needed, 120 MiB free)`. During a clone the runner sums
the sizes of the files of `.new-ITEMID-RID` every two seconds and stops git when the sum passes
`CLONE_MAX_BYTES`: `the clone passed 2 GiB and was stopped; use --depth 1, or --max-size 8G`.
*Weak point:* the sum counts for each entry the larger of its length and the blocks the volume
gave it, the walk of a big tree takes
time, and git may write a pack faster than two seconds; the ceiling is "about", and the free-space
check is the real protection. **Default: a full clone** (§6.6 explains), `--depth N` and
`--blobless` exist on the CLI (§9), are not stored (they are a decision of one device), and
a shallow or blobless clone says so in `status`.


## 6. Running git (D52)

This is the threat model. **The address, the reference and the pin come from the store, and the
store comes from sync: they are written by another device, or by a server that is not this
person's.** They are untrusted. The clone is the one place where `noted` makes another program
act on them, so everything below is made so that a hostile value costs a refused command and
nothing else. What a hostile *repository* can do (its files, its `.gitmodules`, its
`.gitattributes`) is covered in the same table.

### 6.1 Principles

1. **No shell.** `std::process::Command::new("git")` with an argument vector; no string that
   another program parses is built from a value. (The browser's copy-able command is text for a
   person and is quoted by `shell_quote`, §11; `noted` never runs it.)
2. **Every positional after `--`; every option value in the form `--option=VALUE`; no value of
   ours starts with `-`.** E1 is why: an option that reaches git as an option runs a program
   (`--upload-pack`), and `--` turns the same text into a repository name. The destination is
   ours, absolute, and never starts with `-` (E1: git makes a directory named `--`). Two checks,
   not one: the pure functions of §8.2 refuse a value that starts with `-`, and the builder of
   a call (`GitArg::value`) refuses it again, so a new call that forgets the first is caught by
   a test (§12).
3. **The environment is cleared and rebuilt** (§6.3): a `noted repo` run from a git hook or an
   alias inherits `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_SSH`, `GIT_PROXY_COMMAND`
   and `GIT_EXEC_PATH` of someone else; none of them reaches our git.
4. **What the transport may be is told to git by the environment, not by what the address
   looks like** (E2): our check refuses a bad address, and `GIT_ALLOW_PROTOCOL` refuses it
   again inside git, also for an address that the user's own `url.….insteadOf` rewrote (E18).
5. **A clone is operated on by explicit `--git-dir` and `--work-tree`** (E13), never by a
   search upward from a directory, so that a clone whose `.git` is gone cannot make `noted`
   run git against the store's own repository (the store's `.gitignore` names `.noted/`, so a
   store is often a git repository itself).
6. **Anything that git prints and that `noted` shows is cleaned first** (§6.7).

### 6.2 What an address is (`RepoInput::parse`, `check_address`; D49)

`RepoInput::parse(text)` trims the ends, splits at the **first `#`** (the rest is the
reference), and checks the two parts. Four forms; each ASCII only (an internationalised host is
written in punycode: a look-alike host is a spoofing risk and git has no use for it):

| Form | Example | Rules (all of them) | What `git` receives |
|---|---|---|---|
| HTTPS or HTTP | `https://example.org/team/repo.git` | scheme `https` or `http`; **no user part** (`@` anywhere in the authority is refused: "the address has a user name or password; git asks for credentials itself"); host and optional port; path of the characters `A-Z a-z 0-9 . _ ~ / % + @ -`, no `..` segment (also as `%2e`); a `%` is followed by two hexadecimal digits; an escaped control character (`%00` to `%1F`, `%7F` to `%9F`) and an escaped slash or backslash (`%2f`, `%5c`, either case) are refused (for `ssh://` git decodes the whole path before it asks the remote side, so `..%2fb` would arrive as `../b`; over http it sends the text as it is; the check follows neither decoder); no `?`, no `#`, no `:` in the path | the address as typed |
| `ssh://` | `ssh://git@example.org:2222/team/repo.git` | optional user `[A-Za-z0-9][A-Za-z0-9._-]*` (no colon, so no password); host; port 1 to 65535; the same path rule, starting with `/` | the address as typed |
| scp-like | `git@example.org:team/repo.git` | optional user as above; host; `:` ; path of the same characters, **not starting with `-`** (the remote side would read `git-upload-pack '-x/repo'` and a path that starts with `-` may be taken for an option by a remote that does not protect itself) and not containing `..` | the address as typed |
| GitHub shorthand | `OWNER/REPO` | exactly one `/`; owner `[A-Za-z0-9]([A-Za-z0-9_-]{0,37}[A-Za-z0-9])?` (`_` only inside); repo `[A-Za-z0-9_.][A-Za-z0-9._-]{0,99}` (so `.github` is one), not `.`, `..` or `.git`, and not ending in `.git.git` | `https://github.com/OWNER/REPO.git`, built by `Repository::clone_address()` |

A **host** is `[A-Za-z0-9]([A-Za-z0-9.-]{0,251}[A-Za-z0-9])?`: it never starts with `-`, a dot, or
anything else that `ssh` could take for an option (E3: git blocks `-oProxyCommand=x:path` and
`ssh://-oProxyCommand…` as a "strange hostname", **but not** `git@-oProxyCommand=x:path`; ours
refuses all three before git sees them). No IPv6 literal in M12 (a bracketed host; rare, and one
more grammar to get right; the message says so).

**Refused, each with its own sentence:** `git://` ("the git protocol is not encrypted"), `file://`
and any path (`/x`, `./x`, `../x`, `~/x`, `C:\x`: "a path is not the same on another device"),
`ext::…`, `ftp`, any `scheme::`, **every other `SCHEME://`** (a value with a `://` is accepted only when the text before its first `://` is exactly `https`, `http` or `ssh`: git reads that text as the name of a protocol or of a helper program, whatever it is, so `9://x` runs `git-remote-9` and `git@host://x` names the protocol `git@host`), `-` first, a space or control character or quote anywhere,
`HOST/OWNER/REPO` ("write the full address for a host other than GitHub"), more than
`MAX_GIT_ADDRESS_BYTES`. The "refused" sentences are the first thing a person who typed a path
sees, so they say what to type instead.

**`http://` stays accepted, with a notice (R170-8; Q50).** The reason given for refusing `git://`
(not encrypted) is true of `http://` too, and the review asked for the same refusal or a stated
reason. *Why it stays (my reading, for the owner to overrule):* an intranet mirror, a lab server
and a local test server are often plain `http://` and `file://` is refused, so a refusal would leave
such a repository with no way in; `git://` has no such common use. *What it costs, said plainly:* over plain HTTP a credential helper
that has an entry for that host sends the password in the clear; a first `clone` with no pin **pins
whatever a man in the middle served**; and sync spreads that pin to the owner's other devices, which
then clone and run `git` against what that pin says (still only `git`'s hardened calls, §6.3, but
the content is the attacker's). *What is done about it:* `check_address` stays `Ok(AddressKind::Http)`
and every front end **that writes an address** prints one line (`repository::HTTP_NOTICE`, a
constant of `repository.rs`): `noted repo add` and `edit` on standard error as `noted: note: …`
after the result line; the TUI's `g` and `r` append it to the message that says what was written;
the browser's Add and Edit pop-overs carry a shorter hint under the address field, always (the page
cannot know what will be typed without a script: "an http address is not encrypted: use https if the host has it"), and the card of a repository whose address is
`http` shows it as one more line of text (no new hook: a test finds it by its text). The sentence
is: `this address uses http, which is not encrypted: what is fetched can be read and changed on the way, and the pin made from it is synced; use https if the host has it`. **Q50** is whether to refuse `http://` like `git://`
(default: keep it, with the notice).

**`OWNER/REPO`: one mechanism, GitHub over HTTPS; `gh` is never run (D49, Q43).** The two ways
that were asked about: (1) `gh repo clone OWNER/REPO` when `gh` is on `$PATH`, else GitHub
over HTTPS; (2) always GitHub over HTTPS. **I choose (2).** *Why:* (a) the same reference gives
the same clone, with the same `origin`, on every device, with or without `gh`; with (1) the
protocol is `gh`'s `git_protocol` setting of the device (`gh repo clone --help`: "the protocol
is read from `gh config get git_protocol`"), so one device has an `https://` origin and another an
`ssh` one, and `status` cannot compare the origin with the address; (b) `gh` makes API requests,
adds an `upstream` remote for a fork (`--help`), and starts git itself with its own arguments
(`gh repo clone <repository> [<directory>] [-- <gitflags>...]`): to make that as safe as §6.3
I would have to pass the whole hardening as `<gitflags>`, where a git option for `clone` is not a
git option for the commands around it, and **I could not run `gh` here** (it needs the network), so
that path would ship untested; (c) it is a second program that can change under us, and a second
way to fail with its own messages. *What it costs:* a private repository needs credentials for
`https://github.com`, which an installed `gh` can provide as git's credential helper
(`gh auth setup-git`; documented by `gh`, **not tried**), or a person writes the SSH address in
full (`git@github.com:OWNER/REPO.git`). *Rejected:* (1), and a setting in `local.toml` that picks
the protocol per device (a device setting that changes what a synced reference means). If the
owner wants (1), Q43 says what it adds.

### 6.3 The environment and the options of every call

`GitCall::env()` is built from nothing:

| Variable | Value | Why |
|---|---|---|
| copied: `PATH`, `HOME`, `USER`, `LOGNAME`, `TMPDIR`, `XDG_CONFIG_HOME`, `SSH_AUTH_SOCK`, `http_proxy`, `https_proxy`, `all_proxy`, `no_proxy` (and the upper-case names), `SSL_CERT_FILE`, `SSL_CERT_DIR` | as they are | the user's git configuration, keys, agent and proxy; their own config is trusted as their own (E5: it can run programs, and it can only be written by them) |
| `GIT_ALLOW_PROTOCOL` | `http:https:ssh` | E2: beats `protocol.allow` of any config; refuses `ext`, `file`, `git`, `ftp` and unknown helpers also after an `insteadOf` (E18). The tests' runner adds `file` (§12) |
| `LC_ALL` | `C` | the texts that §6.9 recognises are git's English ones |
| `GIT_OPTIONAL_LOCKS` | `0` | E16: a `status` does not rewrite the index |
| `GIT_LFS_SKIP_SMUDGE` | `1` | a repository that uses git-lfs gets its pointer files, not a download of unbounded size from a server that its `.lfsconfig` names (git-lfs's documented switch; **tried on C1** with git-lfs 3.8.1, §6.5, C4 not tried; without git-lfs installed it does nothing) |
| `GIT_CEILING_DIRECTORIES` | the directory that holds `repos/` | belt and braces beside `--git-dir` (E13, Y4) |
| **batch only:** `GIT_TERMINAL_PROMPT` | `0` | E15 |
| batch: `GIT_ASKPASS`, `SSH_ASKPASS` | the empty string | E15: `GIT_TERMINAL_PROMPT=0` alone does not stop an askpass program; an empty `GIT_ASKPASS` did, with `SSH_ASKPASS` set |
| batch: `GCM_INTERACTIVE` | `never` | git-credential-manager's switch (**not tried**; unknown to others) |
| `GIT_SSH_COMMAND` | batch: `ssh -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=15 -o ServerAliveCountMax=4`; interactive: the same without `BatchMode=yes` | E3: it beats a `core.sshCommand` in the user's config **and in the clone's own** (E5c); `BatchMode=yes` makes `ssh` never ask on `/dev/tty` (which a child with a redirected stdin can still do: only this stops it); an unknown host key then fails with `Host key verification failed.` instead of a question. The option names are OpenSSH's; **not run against a real `ssh`** |

*What this costs a user:* their `core.sshCommand` is not used (their `~/.ssh/config` is: `Host`,
`IdentityFile` and `ProxyCommand` there work); their credential helper **is** used (it is how
a private HTTPS repository works without `noted` holding a token). *Rejected:*
`-c credential.helper=` (then no private HTTPS repository can be cloned except by putting a
token in the address, which would be synced: worse), and `GIT_CONFIG_NOSYSTEM=1` (on this
Mac the system config is where Apple's git sets `osxkeychain`; not looked at beyond that
sentence's reason, **not tried**).

Options in every call, in this order after the global `--git-dir`/`--work-tree` (`HARDEN`):

```
-c core.hooksPath=/dev/null    -c core.fsmonitor=false    -c core.askPass=
-c submodule.recurse=false     -c transfer.fsckObjects=true
-c fetch.fsckObjects=true
-c gc.auto=0                   -c maintenance.auto=false
-c advice.detachedHead=false   -c color.ui=never
-c http.lowSpeedLimit=1000     -c http.lowSpeedTime=60
```

*Why each:* `core.hooksPath` and `core.fsmonitor` are E4 and E5 (a program that runs on
`switch` and on `status`; both stopped by `-c`); `core.askPass` empty closes the config twin of
`GIT_ASKPASS` (**not tried**: the other keys are); `submodule.recurse` and the call-level
`--no-recurse-submodules` are §6.5; `transfer.fsckObjects` makes the receiving side refuse a
malformed object, of which E6 shows one case (a `.gitmodules` url that starts with `-`:
`fsck error in packed object`; its cost on a large clone is **not measured**), and `fetch.fsckObjects`
beside it because git reads `fetch.fsckObjects` first and `transfer.fsckObjects` only when that is
unset, so a user's `[fetch] fsckObjects = false` would switch the check off for every clone and fetch
(shown in `tests/real_git.rs`); `gc.auto` and
`maintenance.auto` keep git from starting a **detached background process** that outlives the
call and our kill (E17's group kill reaches the group, a detached daemon leaves it; accepted by
git 2.54 without an error, X6; that it then does not start is **not tried**); `advice` and
`color` are for clean output; `http.lowSpeed*` stops a stalled HTTP transfer (git's documented
keys, **not tried**). The user's global config still applies for everything else: proxies,
`url.….insteadOf`, credential helpers, `http.sslVerify` (theirs).

### 6.4 The calls

`D` is the clone's directory `STORE/.noted/repos/ITEMID-RID` (absolute); `N` the temporary one,
`STORE/.noted/repos/.new-ITEMID-RID`; `ADDR` the address that `clone_address()` gives; `REF` and
`PIN` pass the checks of §6.2 and §3. `G(X)` = `--git-dir=X/.git --work-tree=X`. The working
directory of every call is `STORE/.noted/repos`. Calls marked net use the network and the
long timeouts; the others use `GIT_LOCAL_TIMEOUT`. Exact vectors (one `GitCall` each, tested
as lists):

| # | Call | `git` + arguments, in order | net |
|---|---|---|---|
| C0 | version | `--version` (once per action; the first line is parsed `git version X.Y…`; `X.Y` below 2.30 is `git 2.17 is too old; noted needs 2.30 or newer`: the options used appeared by 2.29, `maintenance.auto`; only 2.54 was tried) | no |
| C1 | clone | `HARDEN clone --no-recurse-submodules --template= --origin=origin --progress [--branch=REF] [--depth=N] -- ADDR N` | **yes** |
| C2 | has commit | `G(X) HARDEN rev-parse --verify --quiet --end-of-options COMMIT^{commit}` (rc 0 and the id; rc 1: absent, Y1) | no |
| C3 | fetch tip | `G(X) HARDEN fetch --no-recurse-submodules --no-tags --refmap= --progress -- origin +refs/heads/REF:refs/noted/tip`; if its text says `couldn't find remote ref`: the same with `+refs/tags/REF:…`; with no `REF`: `+HEAD:refs/noted/tip`. Then C2 with `refs/noted/tip` | **yes** |
| C3b | fetch a commit | `G(X) HARDEN fetch --no-recurse-submodules --no-tags --refmap= --progress -- origin +PIN:refs/noted/pin` (only when the pin is not in the clone after C3; a server that does not serve a commit by id refuses; on `file://` it worked, F7) | **yes** |
| C4 | move | `G(X) HARDEN switch --quiet --detach --no-recurse-submodules --no-overwrite-ignore -- COMMIT^{commit}` (the flag makes git **refuse** to overwrite an ignored file or directory that the target tracks; without it git overwrote: §7.3a, rows 1 and 2; `^{commit}` makes git read `COMMIT` as an object name, so a branch of the clone named like it does not take over: §6.2a) | no |
| C5 | state | `G(X) HARDEN status --porcelain=v2 --branch -z --untracked-files=no --ignore-submodules=all` | no |
| C6 | origin | `G(X) HARDEN config --local --includes --get-all -z remote.origin.url` (rc 1: none) | no |
| C7 | orphan test | `G(X) HARDEN for-each-ref --contains=HEAD --count=1 --format=%(refname) refs/heads refs/tags refs/remotes refs/noted` (the four patterns are constants; empty: no ref that a person or `noted` keeps holds HEAD) | no |
| C8 | ancestor | `G(X) HARDEN merge-base --is-ancestor A B` (rc 0 yes, 1 no) | no |
| C9 | count | `G(X) HARDEN rev-list --count PIN..HEAD` and `HEAD..PIN` (`status`'s "ahead by N") | no |
| C10 | shallow | `G(X) HARDEN rev-parse --is-shallow-repository` | no |

*Why the tip is fetched into `refs/noted/tip`, by `refs/heads/REF` first:* F1 and F1b. A plain
`fetch -- origin REF` leaves the answer only in `FETCH_HEAD`, which the next fetch replaces and
a `gc` may let go of (the pinned commit would be unreferenced); a refspec to `refs/noted/tip`
keeps the objects alive, resolves an annotated tag (`cat-file -t` says `tag`; `^{commit}` gives
the commit, F1b) and **leaves the old value when the ref is missing** (F2: rc 128, tip
unchanged). A name that is both a branch and a tag is where git disagrees with itself: `clone
--branch=dup` took the **branch** (`a0fd325…`), `fetch -- origin dup` took the **tag**
(`8c04e59…`, F1b); so C3 names `refs/heads/REF` first, the order `clone --branch` uses (F8), and
the tag only when there is no such branch. The fetch does **not** update `refs/remotes/origin/*`
or any branch or tag of the clone: after `noted repo update` a `git branch -r` in the clone is as
it was (a user who works in the clone runs their own `git fetch`; one more fetch of ours would be
a second network call for a result nobody asked for). **That holds because C3 and C3b carry
`--refmap=`** (R170-10): the first version of this table had no such option, and git then also ran
the clone's configured refspec `+refs/heads/*:refs/remotes/origin/*` on the way. Lab `f7.sh` (git
2.54.0): before, `refs/remotes/origin/main` and `origin/HEAD` at `5db029b`; after C3 as first
written, both at `3ada7cb` (moved) with `refs/noted/tip` at `3ada7cb`; after C3 with `--refmap=`
both still `5db029b` and `refs/noted/tip` at `3ada7cb`; C3b left them alone either way
in the lab, and carries `--refmap=` so that the two calls are written alike. The real-`git` case of §12 and `DESIGN.md` §11 checks
`for-each-ref refs/remotes` before and after `update`. *Rejected:* `git pull` and `git fetch`
with `--tags --force` (it moves the user's local tags: E12), `--prune` (deletes refs), a
`git remote set-head` (a ref write and a call).

*Why C7 names four patterns, and why C3b writes a ref:* with no pattern `--contains=HEAD` also
names `refs/stash` and `refs/bisect/*`, which are not places that keep work. A person commits on
a detached HEAD (nothing holds the commit) and stashes an edit: the stash holds the commit as its
parent, C7 said `refs/stash`, HEAD looked safe to leave, and after `git stash pop` nothing held it
(lab `f2.sh`; the reviewer's e4 and e8 agree). `refs/bisect/bad` did the same during a bisect. So
C7 counts only the refs from which a person finds a commit again, **branches, tags and
remote-tracking refs**, and the two refs that `noted` itself writes with commits that came from the
remote, `refs/noted/tip` and `refs/noted/pin`. The last two are needed: C3 does not move
`refs/remotes/origin/*` (§6.4, below), so after one `update` that detached HEAD at the tip, the
next `inspect` finds HEAD held by no branch and no remote-tracking ref, and `noted` would refuse
to move its own detached HEAD (lab `f9.sh`: the three patterns say nothing, with `refs/noted` the answer
is `refs/noted/tip`). The same for a pin fetched by C3b, which a plain `fetch -- origin PIN` leaves in
`FETCH_HEAD` only; `+PIN:refs/noted/pin` keeps it. A commit that the user makes on top of either ref
is **not** contained by it, so it stays guarded (same lab: the answer is empty). *Not tried:* a
server that refuses `+PIN:refs/noted/pin` and serves a bare `PIN` (the case of C3b today: both are
a fetch by id).

**The clone is `--origin=origin`** (so a configured `clone.defaultRemoteName` does not rename
it), **with `--template=`** (E4: no hooks directory at all), **full history** (§6.6), **all
branches and tags** (no `--single-branch`: the point is the whole repository on the device), and
**no `--no-checkout`** (not tried; one checkout is simple).

### 6.5 What each threat meets

| Threat | Defence | Shown by |
|---|---|---|
| a value that git reads as an option (address, `REF`, `PIN`, directory) | the pure checks; `--` before positionals; `--option=VALUE`; `GitArg::value` refuses a leading `-`; the destination is ours | E1 (`PWNED` made by `--upload-pack=`; not made with `--`), `fetch -- origin -x` is `couldn't find remote ref -x` (X1) |
| a transport that runs a program or reads a file: `ext::`, `file://`, a path, `git://`, a helper `foo::` | `check_address` and `GIT_ALLOW_PROTOCOL=http:https:ssh` inside git (also after `insteadOf`) | E2 (`ext` ran with `protocol.allow=always` in config; refused under the variable), E18, E19 |
| an ssh host that is an option (`-oProxyCommand=…`) | host grammar of §6.2; git's own "strange hostname" block for two of three forms | E3 |
| a hook | `--template=` for the clone, `core.hooksPath=/dev/null` for every call | E4, E5 |
| `core.fsmonitor`, `core.sshCommand`, `core.hooksPath` in the clone's own config | `-c core.fsmonitor=false`, `-c core.hooksPath=/dev/null`, `GIT_SSH_COMMAND`. **A clone's config is written by the user or by a program that runs as the user**: nothing a remote sends ever lands in it | E5, E5c |
| submodules | **not recursed**: `clone --no-recurse-submodules`, `fetch --no-recurse-submodules`, `switch --no-recurse-submodules`, `-c submodule.recurse=false`, `status --ignore-submodules=all`. Reason: a submodule's address is data of the *repository*, which no one has checked; cloning it would run the transport code with an address that `check_address` never saw, and recursion multiplies the size. A person who wants them runs `git -C "$(noted repo path …)" submodule update --init`, under their own config | E6 (a hostile `ext::` and a `--upload-pack=` url in `.gitmodules` did nothing on a plain clone; `fsckObjects` refused the dash url); **a `--recurse-submodules` run was not tried** |
| credentials in the address | refused when written (§6.2); a token in the address would be synced | — (a rule) |
| a prompt that would take the terminal | batch mode (§6.3) and stdin `/dev/null`; in the TUI always batch | E15; **ssh's `/dev/tty` prompt under `BatchMode` not tried** |
| a program that reads `/dev/tty` anyway | the child is in its own process group, so reading the terminal stops it (SIGTTIN) and the timeout ends it: `TERM`, then `CONT` (a stopped process does not act on `TERM` until continued), then `KILL`. **Not tried** | E17 (group kill) |
| `#BRANCH` that is an option, a refspec or a revision expression | `check_ref`: ASCII `[A-Za-z0-9._/+-]`, the rules of `git check-ref-format` and more (§6.2a below); passed as `--branch=REF` or inside `+refs/heads/REF:refs/noted/tip` | E1, E10, E11 |
| a local branch or tag of the clone that is named like the pin (a person made `refs/heads/<40 hex>`) | C4 passes `COMMIT^{commit}`, so git reads an object name and never a ref (§6.2a); `check_ref` refuses a name of exactly 40 or 64 hex digits | lab `f7.sh`: with the branch present, `switch --detach -- X` went to the branch's commit with an ambiguity warning, `-- X^{commit}` to the pin |
| clone into or next to another repository; a vanished `.git` | `--git-dir`/`--work-tree`, `GIT_CEILING_DIRECTORIES`, the final component must be a real directory containing a `.git` directory (`symlink_metadata`) | E13, Y4 |
| two processes on one clone | the advisory lock of §5.3 | — |
| a path from an id that is not an id | the name is `ITEMID-RID` after both parse as ids, no other character | `id.rs:89` |
| a half-made clone after a crash, a `KILL`, a full disk | clone into `.new-ITEMID-RID`, rename; remove it on failure | E17, E9, X4 |
| a repository that is too big | free space before; the size watcher; timeouts (§6.6, §6.8) | E14 |
| hostile output of git (escape sequences from a remote's message, E3/Y3/Z2) | §6.7 | Y3, Z2 |
| a repository that uses git-lfs | `GIT_LFS_SKIP_SMUDGE=1` on every call (§6.3). **Tried on C1 with the real git-lfs 3.8.1** (R170-4, lab `f4.sh`; the user's global config defines `filter.lfs.*` as `git lfs install` does; a repository with `*.bin filter=lfs` and an `.lfsconfig` whose `lfs.url` is a closed loopback port): without the variable C1 **went to the url of the repository's `.lfsconfig`** and failed (`Error downloading object … batch response: Post "http://127.0.0.1:9/…"`), so a remote chooses a server that a filter of the user's config then contacts; with the variable C1 exited 0 with no such error and `big.bin` held the pointer text (`version https://git-lfs.github.com/spec/v1`). **C4 with git-lfs was not tried** (my script for it failed before it ran), nor a clone whose own config has `lfs.*` keys | R170-4, D-1 (`f4.sh`, `f4b.sh`) |
| `.gitattributes` filters and `diff` drivers | **A filter that the user's own configuration defines runs** on the remote's content during C1 and C4, as it does in their own `git clone`: the remote's `.gitattributes` names it and `HOME` and `XDG_CONFIG_HOME` (§6.3, copied on purpose: proxies, credential helpers, `insteadOf`) bring its definition. `noted` does not read `.gitattributes` and does not turn filters off. **Q49 asks whether it should.** A filter or `core.alternateRefsCommand` that someone wrote into **the clone's own config** also runs (on C4 and on C3 with an alternates file): only a local edit of the clone puts it there, so it is the user's own power; `core.hooksPath`, `core.fsmonitor` and `core.sshCommand` of that config did not run on C3, C4 or C5 (HARDEN wins; the first two are overridden by `-c`; `core.sshCommand` is not used on a `file://` call, and on an ssh address `GIT_SSH_COMMAND` should take precedence by git's documentation: **not tried**) | R170-4: `f4.sh` E-filter-1 (user's `filter.mine.smudge` ran 2 times in C1), E-filter-2 (0 times with `-c filter.mine.smudge=`), E-filter-3 (a filter in the clone's own config ran 1 time on a checkout); `f4c.sh` (`alternateRefsCommand` ran 2 times on C3; nothing ran on C4 and C5 from the other three keys); a `diff` driver **not tried** |
| a hostile tree (`.git` in a path, symlinks that escape, device names) | git's own refusals on checkout (`verify_path`, `core.protectHFS`/`protectNTFS`) plus `transfer.fsckObjects` | **not tried** |
| a redirect from https to something else | `GIT_ALLOW_PROTOCOL`; git's rule that a redirect stays http(s) | **not tried** |

**§6.2a the reference.** `check_ref(s)`: 1 to `MAX_GIT_REF_BYTES` bytes of `[A-Za-z0-9._/+-]`;
not starting with `-`, `.`, `/` or `refs/`; not ending with `/`, `.` or `.lock`; no `..`, no `//`, no
`/.` and no `.lock/` inside; not `@`, not `HEAD`, **and not a name of exactly 40 or 64 hexadecimal digits**, of either case (the sentence is `a
commit id is a pin, not a reference; write a branch or tag name`). It is **stricter than git** on purpose (E11:
git's own `check-ref-format --branch` accepts `@` and non-ASCII, and refuses `-x`, `a b`, `a:b`,
`a..b`, `a~1`, `a^`, `a?b`, `a*b`, `a[b`, `a\b`, `.lock`; and it accepts a branch named like 40 hex digits, `check-ref-format --branch
<40 hex>` says yes, which ours does not); a test checks the other direction:
**what ours accepts, `git check-ref-format --branch` accepts** (§12). It is a *short* name, a
branch or a tag (`refs/…` is refused: "write the branch or tag name, not the full ref"). The
pin is 40 or 64 lower-case hex digits.

*Why a hex name is refused (R170-7).* A reference of 40 digits is ambiguous with a pin: `switch`
reads its argument as a branch name before an object name, so after `git branch <PIN> <OTHER>` (a
person's own doing in the clone, or `clone --branch=<40 hex>` against a remote that has such a
branch) `switch --detach -- PIN` **moved to the branch's commit, with exit code 0 and only a
warning** (`warning: refname '…' is ambiguous`; lab `f7.sh`; the reviewer's `e10.sh` and
`e11.sh`). Two defences, either would do: `check_ref` does not accept such
a name for a *reference* that `noted` stores, and C4 names `COMMIT^{commit}` (the same lab: the pin
again, the warning still printed on stderr, which `noted` shows only through `clean_line`). A tag
and a remote-tracking ref named like the pin did not take over in the lab (`switch` took the
object). C2 (`rev-parse --verify --quiet --end-of-options COMMIT^{commit}`) reads the object
already. *Not tried:* a 64-digit name in a SHA-256 repository (no such repository was made).

### 6.6 How much is cloned

**A full clone is the default**: every branch, every tag, the whole history. *Why:* the owner's
word is "vendoring + easily finding related repos": the repository on the device so that it can
be read, searched and built offline, at the commit the reference names. A shallow clone
(`--depth 1`, E14) has one commit: **it cannot hold an older pin** (`cat-file` on an older
commit: `Not a valid object name`), so a device that clones a pin older than the tip would fail,
and a re-pin that goes back would too. A *blobless* clone (`--filter=blob:none`) would be the
right default for the kernel and is **not offered in M12**: git then fetches file contents
lazily **in later commands** (`switch`, `status`), which breaks the line between "local" calls
(30 seconds, no network, §6.4) and "net" calls that this design is built on; E14 also shows that
a server without the capability ignores the filter and sends everything with only a
`warning: filtering not recognized by server`. *Cost:* a very large repository is slow and big,
and the size watcher and free-space check of §5.4 are what stands between a mistaken address and
a full disk. **The CLI has `--depth N`** for one device's first clone (not stored: another
device clones the full history; `status` says `shallow`), and `--max-size`. `update` on a
shallow clone deepens nothing; `clone` of a pin that a shallow clone lacks fetches it by id
(C3b) or says so.

### 6.7 What git prints (`noted_git::text::clean_line`)

Git's output is **untrusted text from a remote**: Y3 and Z2 show a `remote:` line reaching
stderr with `ESC[31m` and the title-setting `ESC]0;…BEL` **unchanged** (git 2.54, Apple, pipe).
A terminal that prints that line obeys it. Rules, all in one pure function with tests:

1. The runner reads stdout and stderr as bytes and decodes lossily (an invalid sequence is `?`).
2. It splits stderr at `\n` **and at `\r`** (E8: progress lines are `\r`-separated) so that
   progress is a stream of lines.
3. `clean_line` removes complete CSI sequences (`ESC [ … final`) and OSC sequences (`ESC ] …`
   up to `BEL` or `ESC \`), then **every remaining control character** (`U+0000` to `U+001F`,
   `U+007F` to `U+009F`: the 8-bit CSI included), the bidirectional controls (`U+200E`, `U+200F`,
   `U+202A` to `U+202E`, `U+2066` to `U+2069`, `U+061C`) and trims; then cuts at 300 characters
   with `…`.
4. Everything `noted` prints or draws that came from git, a stored value, or the directory
   (the address, the reference, a path) goes through it, in the CLI, the TUI and the log.
   `clean_line` is a function of `noted-git`; the CLI and the TUI call it (the TUI has its own
   control-character rule at `worker.rs:587` for other text; the new calls use the shared one).
5. **Interactive mode is the one exception** (§6.9): git writes to the terminal itself, as it does
   when a person runs it, and `noted` does not see the bytes.

### 6.8 Time, cancel, and size

`GitCall` has a timeout: `GIT_CLONE_TIMEOUT` (30 minutes) for C1, `GIT_FETCH_TIMEOUT` (10) for C3
and C3b, `GIT_LOCAL_TIMEOUT` (30 s) for the rest. There is **no idle timeout**: a server that counts
objects for minutes prints nothing, so an idle rule would kill good clones (not measured against a
big server); what ends a stalled transfer is git's own `http.lowSpeed*` and ssh's `ServerAlive*`
(§6.3). A `Cancel` token (an `Arc<AtomicBool>`) is checked every `GIT_POLL`. On cancel or timeout
(or a failed write of the pin before the rename): `TERM` to the process **group**, then `CONT`,
`GIT_STOP_GRACE`, then `KILL` to the group, then `waitid` until the child has gone (E17: the
group held `git`, `sh`, and `sleep`; both signals ended all of them; after `KILL` the
destination was left, so **`.new-ITEMID-RID` is removed by us**, §5.3). The runner stops a clone
that grows past `CLONE_MAX_BYTES` (§5.4: the same path as a cancel). The precedent for the
supervisor is `noted-archive/src/command.rs` (`process_group(0)`, `rustix::process::kill_process_group`,
`waitid` with `NOHANG|NOWAIT`, `retry_on_intr`); it is `pub(crate)` there and its job is another
(one stdout, a byte cap), so `noted-git` has its own, of about 150 lines and the same
primitives. *Rejected:* making `noted-archive` the home of the runner (the server depends
on it, and R1/§8: the server must not link the code that runs git) and sharing code between two
crates for two unlike jobs.

### 6.9 Batch, interactive, and being told what happened

**Batch** (the TUI always; the CLI when `--batch`, or when stdin or stderr is not a terminal):
stdin is `/dev/null`, stdout and stderr are pipes the runner reads, the environment of §6.3, the
timeouts of §6.8, the progress as lines. **Interactive** (the CLI, when stdin and stderr are
terminals, or with `--interactive`; never with `--batch`): the call inherits the terminal,
`GIT_TERMINAL_PROMPT`, `GIT_ASKPASS`, `SSH_ASKPASS` and `GCM_INTERACTIVE` are **not set** and
`BatchMode` is left out, so a password prompt, a passphrase prompt and an unknown-host question
work as in any git; the child stays in the terminal's foreground process group (it must, to read
the terminal); there is **no timeout and no size watcher** (a person is there with Ctrl-C; a
Ctrl-C leaves `.new-ITEMID-RID`, which the next clone of the resource removes and `doctor`
lists). The pure function `choose_mode(flag, stdin_is_tty, stderr_is_tty)` decides and is tested.
`GIT_ALLOW_PROTOCOL`, the `-c` list, `--` and the clean-up of §6.7 for what `noted` itself prints
hold in both.

**What the person is told** (`GitFailure`, from git's English text under `LC_ALL=C`, one plain
sentence each, the rest a clean `git said:` with at most `GIT_MESSAGE_LINES` lines; the matched
phrases are git's and OpenSSH's, **not seen from a real host**, so an unmatched text falls to
the last row):

| Seen in the text | The sentence |
|---|---|
| `Authentication failed`, `could not read Username`, `could not read Password`, `Permission denied (publickey` | `git could not log in to example.org (it needs a key or a password); where git can ask, run: noted repo clone ITEM RID` |
| `Host key verification failed` | `ssh does not know the key of example.org yet; connect once with: ssh git@example.org` |
| `Repository not found`, `does not appear to be a git repository`, `repository '…' not found` | `the repository was not found, or you may not read it` |
| `Remote branch REF not found`, `couldn't find remote ref` | `the branch or tag 'REF' is not in the repository` |
| `transport '…' not allowed` | `git refused the address: only https, http and ssh are allowed` |
| `Could not resolve host`, `Connection timed out`, `Connection refused`, `unable to access` | `could not reach example.org` |
| `No space left on device` | `the disk is full` |
| timeout, cancel | `git took longer than 30 minutes and was stopped` / `stopped` |
| anything else | `git failed (exit 128): ` and the cleaned lines |

The `noted repo clone ITEM RID` in the first row is the same command that the CLI runs
**interactively when it is typed in a terminal**: that is "how the same clone is done from the CLI
where git may prompt" (the TUI's panel offers it for copying, §10).


## 7. What `noted` does to a clone, and what it never does (D51)

### 7.1 The state of a clone: asked for, never stored

`inspect` (a function of `noted-git`, local calls only, no network) answers for one repository
resource on this device. It is run by `noted repo status`, by the TUI's `s`, and as the first
step of `clone` and `update`. **Nothing draws it, refreshes it or stores it**: a page or a frame
that showed it would have to run `git` on every draw (R1). Its steps: the final component of `D`
is a real directory (`symlink_metadata`) with a `.git` directory, else `no clone` (absent) or
`broken`; C6 (the origin) against `clone_address()`; C5 (commit, branch or detached, tracked
changes, as one answer, X2; **any text on C5's stderr, with an empty answer and exit code 0, is read as `tracked changes`** and git's line is added to the sentence: §7.3a, row 10); with a pin, C2 on it, then C8 both ways and C9 for the counts; with
a detached HEAD C7; C10. **And one read of the file system, no `git` call (R170-6):** whether an
**operation of the user's own is in progress**, by `symlink_metadata` of `D/.git/rebase-merge`,
`rebase-apply`, `MERGE_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD` and `BISECT_LOG` (present: yes; the
first that exists, in that order, names it: `a rebase`, `a merge`, `a cherry-pick`, `a revert` or
`a bisect`). Any other answer than "not there" (an error that is not `NotFound`) counts as present,
as an unreadable C5 does. It is a flag, like `shallow`: it does not change which of the states
below is seen.

| State | Seen when | `noted repo status` says |
|---|---|---|
| no clone | `D` is absent | `no clone on this device` and the command that makes one |
| broken | `D` exists and is not a repository (no `.git` directory, or git says so) | `the directory … is not a git repository; move it away and run noted repo clone` |
| elsewhere | `remote.origin.url` is not `clone_address()` | `the clone's origin is X; the reference says Y` (§7.4: why and what to do) |
| no pin | the reference has none | `not pinned; noted repo update pins the tip` |
| at the pin | HEAD is the pin | `at the pin 4f0b6a5 (main)` or `(detached)`, and `, tracked changes` when C5 shows entries |
| behind the pin | the pin is in the clone and HEAD is an ancestor of it | `behind the pin by 3 commits: another device pinned a newer commit; noted repo clone moves this one` |
| ahead of the pin | HEAD descends from the pin | `ahead of the pin by 2 commits` |
| elsewhere in history | the pin is in the clone and the two are not ancestors of each other | `HEAD 9aa1c20 is not on the line of the pin 4f0b6a5` |
| pin missing | the pin is not in the clone | `the pin 4f0b6a5 is not in this clone; noted repo clone fetches it` |

Flags added to a state: `tracked changes`, `HEAD on no branch or tag (commits would be
lost by moving)`, `shallow`, and `a rebase (a merge, a cherry-pick, a revert, a bisect) is in
progress` (R170-6: `at the pin 4f0b6a5 (detached), a bisect is in progress`). A state is a sentence for a person and a value of an enum for the
code (`CloneState`, with `Display` writing the sentence), so the CLI, the TUI and the tests share
it.

### 7.2 `clone` (D51; `noted repo clone`, the TUI's `c`)

*"Put this repository on this device, at its pin."* Steps, in order; each failure stops with
its sentence and nothing later runs:

1. C0; the stored address, reference and pin pass their checks, else `this address fails its
   check: …` (a stored bad value is never given to git).
2. The per-clone lock (§5.3), else `another noted process is working on this clone`.
3. **No `D`:** free space (§5.4); C1 into `N` (`--branch=REF` when a reference is stored,
   `--depth=N` when asked). With a pin: C2 on it; absent: C3b, then C2; present and not the HEAD:
   C4 to it (a fresh clone has nothing to lose). Absent still: the clone is kept at the tip and
   the answer is `PinMissing`. Rename `N` to `D`. **Without a pin: the pin is the HEAD commit**
   (C2 on `HEAD`), written by `pin_repository` (D53) *after* the rename: "records the commit it
   cloned". A stale write (the item changed while git ran) leaves the clone and says so.
4. **`D` exists:** `inspect`. `broken` and `elsewhere` stop here (§7.4). `no pin`: nothing is
   changed, the sentence says `noted repo update`. `at the pin`: nothing to do. `pin missing`:
   C3 (the tip), and C3b if still absent, then a state again. `behind`, `ahead`, `elsewhere in
   history`: **move HEAD to the pin (C4) only if it loses nothing**: no tracked changes, **no operation
   in progress (§7.1)**, and HEAD is on a branch, or detached with C7 naming a ref. Otherwise stop
   with `the clone has tracked changes (or commits on no branch); nothing was moved`, or, for an
   operation, `a rebase is in progress in the clone; finish or abort it first; nothing was moved`
   (the noun is the flag's). **A C4 that
   git itself refuses** (exit code 1 or 128: an ignored or untracked file in the way, §7.3a) is
   the same answer with git's first line, cleaned (§6.7): `nothing was moved: git said …`. The
   clone is as it was; `clone` writes nothing then (R5).
5. The pin is **never written by an existing clone's `clone`** (R5).

### 7.3 `update` (D51; `noted repo update`, the TUI's `u`)

*"Fetch the reference again and pin the tip."* The one command that moves the pin.

1. C0, checks, lock as in §7.2; `inspect` (a state of `no clone`, `broken` or `elsewhere` stops).
2. C3: the tip of the reference (branch first, tag second, the default branch when none is
   stored) into `refs/noted/tip`; its commit is `TIP`. A failure leaves the pin and the clone as
   they were (F2).
3. `pin_repository(PinChange { address, git_ref, pin: Some(TIP) }, Expect::Hash(h))`, where `h` is
   the hash the **caller** had when it started (§8.3). The call is made **only when `TIP`
   differs from the stored pin**; equal: `the pin is already the tip`. Stale (`OpError::Store(StoreError::Stale)`): `the
   item changed while git was running; nothing was written; run it again` (the objects fetched
   stay; the second run is fast).
4. **Move HEAD to `TIP` (C4) only if it loses nothing** (the rule of §7.2.4). Otherwise
   `pinned 4f0b6a5; the clone was not moved (tracked changes)`, or `(a bisect is in progress)`, or, when git refused C4,
   `pinned 4f0b6a5; the clone was not moved (git said: …)`: the pin is a statement about
   the repository, the clone is the user's, and the two may differ; `status` says so. The pin of
   step 3 **stays written** in both cases: a refused move is not a reason to forget that the
   reference moved.
5. `update --to COMMIT` pins a commit of the user's choice: `COMMIT` is 40 or 64 hex digits (a
   name could move, so none is accepted), must be in the clone (C2; C3 and C3b to fetch it) and
   goes through steps 3 and 4. Without a clone it is refused.

**Update with local changes or a detached HEAD: pin, and move only when nothing is lost.**
*Why not refuse the whole update:* then a clone with an edited file could not record that the
reference moved, and the person who edited a file in a vendored copy is exactly the one who needs
to say "the pin is newer, my copy is behind". *Why not move anyway:* `switch` carries a
non-conflicting edit along (E7) and refuses a conflicting one; neither is a decision `noted`
should make for someone's work. *Rejected:* `git stash`, `reset --hard`, `clean`, `checkout -f`
(R4).

### 7.3a What a move can touch that `status` does not show

C5 is `--untracked-files=no`, so it says nothing about an untracked or an ignored file, and
`--ignore-submodules=all` hides a submodule's work. A move (C4) can be blocked or hurt by any of
them. **C5 is not the protection; git's own checks inside C4 are.** C5 only decides whether to
try. I ran C4 on a lab clone (`target/wp170/fix1`: git 2.54.0 Apple Git-157; the environment of
§6.3; a bare `src.git` with a commit X that tracks the path and a commit Y that does not; the clone
at Y, moved to X) against everything below that a person can have in a clone and C5 does not list:

| # | The clone has | C5 says | C4 as first written | C4 with `--no-overwrite-ignore` |
|---|---|---|---|---|
| 1 | an **ignored** file `secret.env` that X tracks | nothing | **overwrote it** (exit code 0, the contents were replaced) | refused: `The following untracked working tree files would be overwritten by checkout: secret.env`; the file kept |
| 2 | an **ignored directory** `build/` (with `out.o`) where X has a file `build` | nothing | **replaced the directory by the file** (exit code 0, `out.o` gone) | refused: `Updating the following directories would lose untracked files in them: build`; `out.o` kept |
| 3 | an untracked file `u.txt` that X tracks | nothing | refused, kept | the same |
| 4 | an untracked directory `d/` where X has a file `d` | nothing | refused, kept | the same |
| 5 | an untracked symlink `lnk` to a directory outside the clone, where X tracks `lnk/f` | nothing | not tried | refused (`lnk` would be overwritten); the link and the file behind it kept |
| 6 | on a case-insensitive volume (this one) an untracked `readme` where X tracks `README` | nothing | not tried | refused; `readme` kept |
| 7 | an untracked nested repository `nested/` (own `.git`, a commit, an edit) where X tracks `nested/x` | nothing | not tried | **moved**: `x` was written into `nested/` beside the user's files; nothing was replaced and the nested repository is intact |
| 8 | untracked and ignored files in a directory that X empties of tracked files | nothing | not tried | moved; the directory stays with their files |
| 9 | a tracked file made unreadable (`chmod 000`) that X changes | ` .M` (modified) | refused (`Your local changes … would be overwritten`) | the same |
| 10 | an unreadable directory `sub/` that holds a tracked file that X changes | **nothing on standard output; `sub/s.txt: Permission denied` on standard error; exit code 0** (the clone looks clean) | refused, `sub/s.txt` kept | the same |
| 11 | `assume-unchanged` or `skip-worktree` on a tracked file with an edit, which X changes | nothing | refused, the edit kept | the same |
| 12 | a submodule that the user populated with their own `git submodule update --init`, with a commit and edits of their own, which X removes or turns into a plain directory | nothing (`--ignore-submodules=all`) | not tried | moved; git warned `unable to rmdir 'lib': Directory not empty`; the submodule's files, its `.git` and `.git/modules` kept (a tracked file of X's plain `lib/` was written beside theirs) |
| 13 | the same submodule with an edit of `lib/l.txt` where X tracks a plain `lib/l.txt` | nothing | not tried | refused (`untracked working tree files would be overwritten: lib/l.txt`); the edit kept |

**So C4 carries `--no-overwrite-ignore`** (`git switch` has had it since 2.23, below the 2.30 that
C0 requires; the default is to overwrite). Rows 1 and 2 are the only ones in which git by default
destroyed something; the flag closes both, and the other rows are refused or only add a file.
**What `noted` does with an answer:** a C4 that git refuses is `nothing was moved` with git's first
line (§7.2.4, §7.3.4), never retried with another flag; C5's standard error with any text (row 10)
is `tracked changes`, because a state that could not be read is not a state that loses nothing.

**The other calls, once more.** Which call of §6.4 can write to the working tree or the index?
C1 writes only into `N`, a directory that `noted` made. C4 is the one above. The rest I ran on a
lab clone that had an edited tracked file, an untracked file, an ignored file and a tracked file whose
timestamp was changed (so that git would like to refresh the index), and hashed every file of
the tree, `.git/index` and its timestamp before and after each call: **C2, C5, C6, C7, C8, C9, C10
and both fetches (C3, C3b) changed nothing** in the tree or the index (`f8.sh`). The same `status` run
**without** `GIT_OPTIONAL_LOCKS=0` rewrote `.git/index`: that variable (§6.3) is what makes C5 a read,
so it is not optional. A fetch writes objects, `refs/noted/tip` and `FETCH_HEAD`, inside `.git`.
*Not tried:* a clone whose own config defines a filter or a `diff` driver (C5 may run the user's
own `clean` filter on a file whose timestamp changed: §6.5, the row on filters).

*Not tried, and so not claimed:* sparse checkout, `core.autocrlf`, `core.symlinks=false`, a
file that another process writes during C4 (the window is one `git` call, and the checks inside C4
are the only guard), a `git` other than 2.54.0. The table lists what I thought of, not what can
exist. A real-`git` case of §12 shows rows 1 and 2.

**An operation in progress (R170-6).** A rebase, a merge, a cherry-pick or a revert that the user
stopped half way leaves a clean or conflicted tree and, for a rebase, a detached HEAD that no ref
holds. Lab (`f6.sh` and `f7.sh`, git 2.54.0, C4 of §6.4 against each, the tree clean or conflicted
as the operation leaves it): **git refused C4 itself with exit code 128 in all four** (`fatal:
cannot switch branch while rebasing` / `merging` / `cherry-picking` / `reverting`) and changed
nothing, so nothing was lost; but the design had no sentence for it, and the answer would have been
git's raw line. **During a bisect with a clean tree C4 succeeded** (exit code 0, `warning: you are
switching branch while bisecting`) and moved HEAD in the middle of the user's bisect: no file was
lost, the user's bisect was. So `inspect` reads the operation (§7.1, six `symlink_metadata` calls,
no git call) and `clone` and `update` treat it **like tracked changes: the pin is written, HEAD
stays, the sentence names the operation and C4 is not run**. `git am` keeps its state in `rebase-apply` too and would be named `a rebase`
(**not tried**); **`sequencer/`, a `worktree` the user added, `REBASE_HEAD` and a `stash apply` in
progress were not tried** and are not named.

### 7.4 When the origin is not the address

`edit_repository` changes the address and **drops the pin** (§3.4); the clone on this device
still has the old origin. `inspect` says `elsewhere`, and `clone` and `update` refuse with both
ways out, printed with the values quoted: *move the directory away and run `noted repo clone`
(a new clone), or, if the old address was a rename of the same repository, run
`git -C 'D' remote set-url origin 'ADDR'` yourself.* `noted` does not run `set-url` (a write to
the clone's configuration, R4). *Why not fetch from the address anyway* (Z1 shows `fetch --
ADDRESS REF` works without `origin`): the clone's `origin` would then name a repository that its
objects did not come from, and a later `git pull` by the user would go elsewhere.

### 7.5 What a device shows when the synced pin is not its clone

Sync moves the **reference and the pin** (R2), never the clone (R1). A device whose clone is
behind a pin that another device wrote sees exactly that, only when asked:

| On this device | Shows | Does |
|---|---|---|
| no clone | the reference and the pin (all front ends); the TUI's panel says `no clone on this device: c clones it` (a directory name is read at refresh, no git); the browser says it cannot know | `clone` makes it at the pin |
| a clone at the old pin, the new pin is in it | `behind the pin by N commits` | `clone` moves it, if nothing is lost |
| a clone at the old pin, the new pin is not in it | `pin missing` | `clone` fetches and moves |
| a clone with local work | `tracked changes` or `ahead of the pin`, and the pin differs | nothing moves; the sentence names what blocks |
| two devices pin at once | the triple merges as one value (§3.5): one pin wins, the other is in the conflict record | the person re-runs `update` |

### 7.6 What `noted` never does to a clone (R4)

It runs only the calls of §6.4. None of them writes a branch, a tag, the configuration, a
hook, a stash or the working tree **except** `clone` (which makes a new clone), `fetch`
(objects, and `refs/noted/tip`) and `switch` (HEAD and the working tree, only under the rule of
§7.2.4, and **never over an ignored or untracked file**: `--no-overwrite-ignore`, §7.3a). It never runs `push`, `commit`, `merge`, `rebase`, `pull`, `reset`, `clean`, `stash`,
`gc`, `prune`, `config` (a write; C6 reads one key), `remote`, `submodule` or `lfs`, never edits a file in a clone,
never deletes anything in it, and never removes `D` (only `N`, which it made, §5.3).

### 7.7 Deleting the resource

**Deleting a repository resource keeps the clone**, the precedent being Q23 for files ("delete
keeps bytes"): the clone may hold work, and a synced delete from another device must not delete
files on this one (R1, R2: sync never acts on a clone). The browser's and the TUI's confirmation
say it: `remove repository TITLE? A clone on a device stays there.` `noted doctor` lists every
directory of `.noted/repos/` that no resource of the store names, with its path, and says it
may be removed by hand (`rm -r`); it reads the directory names only (`clone_dirs`) and runs no
`git`. *Rejected:* deleting the clone with the resource (a loss of work by a synced action),
and `noted repo remove` (a command that deletes a directory; R4 keeps `noted` from owning one).

## 8. The ops, the runner, and the one path (D53)

### 8.1 Where the code lives

```
noted-core    repository.rs   pure: checks, RepoInput, Repository, clone_address, clone_command,
                              shell_quote, clone_dir_name, clone_dirs (a readdir)
              ops.rs          add_repository, edit_repository, pin_repository
noted-git     NEW CRATE       the only code that starts git: GitRunner, RealGit, FakeGit, GitCall,
                              the calls of §6.4, clean_line, inspect, clone_repository,
                              update_repository
noted         cmd/repo.rs     the CLI              (depends on noted-git)
noted-tui     gitjob.rs       the TUI's git worker (depends on noted-git)
noted-server  pages/repositories.rs   the browser  (does NOT depend on noted-git)
noted-sync    —               (does NOT depend on noted-git)
```

`noted-git` depends on `noted-core`, `rustix` (`process` and `fs`; already in
`[workspace.dependencies]`) and `thiserror`; **no new external crate, no git library**
(fixed point 1). It adds one workspace member (the manifest is `members = ["crates/*"]`, root
`Cargo.toml` line 3: a new directory is a member) and one package line to `Cargo.lock` that WP-174a
writes (`cargo build --offline`; no download). *Why a crate of its own and not a module of
`noted-core` or `noted-archive`:* **`noted serve` must not be able to run git** (fixed point 3):
the server depends on `noted-core` and `noted-archive`, so code in either would be linked into it
and a page could call it. With a crate that the server does not list in its `Cargo.toml`, that
is a fact of the manifest, and a test reads the manifests (`noted-git/tests/boundary.rs`:
`noted-git` is a dependency of `noted` and `noted-tui` only; `noted-core`, `noted-sync`,
`noted-archive`, `noted-server` and `noted-highlight` do not list it). The binary `noted`
contains both, so the guarantee for `noted serve` is *no server page can call it*, plus the
CLI's `serve` command, which is 10 lines of `cmd/serve.rs` that name no git item (checked by the
same test with a text search of that file). **No dependency of `noted-git` on the server or the
sync client.**

### 8.2 The pure part (`noted-core/src/repository.rs`; WP-172a)

```rust
pub enum AddressKind { Https, Http, Ssh, ScpLike, GitHub }
pub struct RepoInput { pub address: String, pub git_ref: Option<String> }
impl RepoInput { pub fn parse(text: &str) -> Result<RepoInput, RepoError>; }   // splits at the first '#'
pub fn check_address(address: &str) -> Result<AddressKind, RepoError>;
pub fn check_ref(git_ref: &str) -> Result<(), RepoError>;
pub fn check_pin(pin: &str) -> Result<(), RepoError>;
pub const HTTP_NOTICE: &str;   // R170-8: the one line of §6.2, printed by every front end that writes an `http` address
pub struct Repository<'a> { pub address: &'a str, pub git_ref: Option<&'a str>, pub pin: Option<&'a str> }
impl Repository<'_> {
    pub fn kind(&self) -> Result<AddressKind, RepoError>;
    pub fn clone_address(&self) -> Option<String>;      // what git receives; None when a check fails
    pub fn host(&self) -> Option<&str>;                  // for the title when there is none
    pub fn clone_command(&self, item: &ItemId, rid: &str) -> Option<String>;      // §11
    pub fn git_command(&self) -> Option<String>;                                  // §11
}
pub fn shell_quote(value: &str) -> String;
pub fn clone_dir_name(item: &ItemId, rid: &str) -> Option<String>;               // None unless both parse
pub fn clone_dirs(store: &Store) -> BTreeSet<String>;                             // readdir; no process
```

`RepoError` is a typed error whose `Display` is the sentence of §6.2 (lower-case, no full stop).
Everything here is pure except `clone_dirs`; no function reads the environment or runs anything.
`Resource` gains `git: Option<String>`, `git_ref: Option<String>`, `git_pin: Option<String>`,
`Resource::kind() -> ResourceKind { Link, File, Repository }` and `Resource::repository()
-> Option<Repository<'_>>`; `Item::needs_schema_3()` (a resource has `git`; R170-9, §3.3 rule 6).

**The three ops** (`ops.rs`; WP-173), each `-> Result<Option<Change>, OpError>`, each checking
`expect` in the shared write path (`checked_item`, `ops.rs:282`), each going through `commit`
(`ops.rs:480-504`), which raises `noted.toml` to 3 in the same batch when the batch needs it:

* `add_repository(store, &ItemId, NewRepository { input: RepoInput, title, note }, Expect, actor)`
  → the new resource's id (`fresh_id`, `ops.rs:591`). Refuses `check_address` / `check_ref` with
  `OpError::Invalid` (a `Problem` that names `resources[n].git` or `resources[n].git_ref`). Writes no pin.
* `edit_repository(store, &ItemId, rid, RepositoryPatch { address, git_ref, title, note }, Expect,
  actor)`: §3.4; the pin is dropped when the address or the reference changes. Refuses a `rid` that
  is not a repository.
* `pin_repository(store, &ItemId, rid, PinChange { address, git_ref, pin }, Expect, actor)`: §3.4.
  Refuses (no write): the resource absent (`OpError::UnknownResource`), not a repository, address or
  reference not equal to the ones in `PinChange` (`OpError::Invalid`, key `resources[n].git`: `the
  reference changed`), a pin that fails `check_pin` (`OpError::Invalid`, key `resources[n].git_pin`).

`set_archive` and `edit_resource` refuse a repository (an archive of a git address is a bad idea;
`edit_resource` is for links and files). `remove_resource` is as it is. `update_item` and
`set_resource_note` are untouched.

### 8.3 The runner and the actions (`noted-git`; WP-174a, WP-174b, WP-175)

```rust
pub trait GitRunner: Send + Sync {
    fn run(&self, call: &GitCall, cancel: &Cancel, line: &mut dyn FnMut(&str)) -> Result<GitOutput, GitError>;
}
pub struct RealGit;                                   // §6.8: spawns, supervises, cleans
pub struct FakeGit { /* a queue of answers, a log of the calls */ }   // tests, also in other crates
pub struct GitCall { pub kind: CallKind, pub args: Vec<OsString>, pub dir: PathBuf,
                     pub env: Vec<(OsString, OsString)>, pub mode: Mode, pub timeout: Duration }
pub struct GitOutput { pub code: Option<i32>, pub stdout: Vec<u8>, pub stderr_tail: Vec<String> }
pub struct Cancel(/* Arc<AtomicBool> */);

pub struct Target { pub item: ItemId, pub rid: String, pub address: String,
                    pub git_ref: Option<String>, pub pin: Option<String>, pub hash: Hash }
pub fn inspect(runner: &dyn GitRunner, store_dir: &Path, t: &Target, cancel: &Cancel)
    -> Result<CloneState, GitFailure>;
pub fn clone_repository(runner: &dyn GitRunner, store: &Store, t: &Target, opts: CloneOptions,
    cancel: &Cancel, progress: &mut dyn FnMut(&str)) -> Result<CloneOutcome, GitFailure>;
pub fn update_repository(runner: &dyn GitRunner, store: &Store, t: &Target, opts: UpdateOptions,
    cancel: &Cancel, progress: &mut dyn FnMut(&str)) -> Result<UpdateOutcome, GitFailure>;
```

**How a result becomes one versioned write.** An action receives `Target` from the front end,
with `hash`: *the hash of the item as the front end showed it when the user pressed the key or typed
the command*. It reads no item (AGENTS: "a body gets its inputs through its signature"). It runs
git, which may take minutes, **outside every lock of the store** (the store's lock is for the
write of a moment; the per-clone lock of §5.3 is a different file). Then, **at most once**, it
calls `ops::pin_repository(store, &t.item, &t.rid, PinChange { address, git_ref, pin }, Expect::Hash(t.hash),
ACTOR)`. The `address` and `git_ref` are those of the `Target`, so a pin found by git for one reference
cannot be written under another. A stale `hash` is `OpError::Store(StoreError::Stale)`; the action returns it as
`GitFailure::Stale` and the front end reloads the item and says so. **The pin is the only write of
`noted-git` to the store**; the clone's files are not store data. The CLI builds the `Target` by
reading the item once at the start of the command; the TUI builds it from the item it drew; the
worker never reads one again.

**The injection.** The CLI constructs `RealGit` in `cmd/repo.rs` and passes it as `&dyn GitRunner`;
the TUI's `gitjob::GitWorker::spawn(runner: Arc<dyn GitRunner>, results)` is called by `lib.rs` with
`RealGit`, and by tests with `FakeGit`. `TuiOptions` does not change. `FakeGit` is
a plain item of `noted-git` (not behind a feature), so the CLI's and the TUI's tests use it with
no extra dependency.


## 9. The CLI (D53; WP-176)

One command with six subcommands, the form of `noted label` and `noted workflow`. `ITEM` is an
item reference as everywhere (a full id or a prefix of at least `MIN_REF_PREFIX` characters,
`Index::resolve`, `index/mod.rs:288`); `RID` is the resource's six-character id and may be left
out when the item has exactly one repository (with two the error names both:
`item 01J… has 2 repositories; name one: r4m7qa (noted source), k2x9pd (docs)`).

| Command | Does | Runs git |
|---|---|---|
| `noted repo add ITEM ADDRESS[#BRANCH] [--title T] [--note N]` | `ops::add_repository`; `ADDRESS` is checked (§6.2) and its sentence is the error. Prints `added repository r4m7qa to item 01J…`, and for an `http://` address one more line on standard error, `noted: note: ` and `HTTP_NOTICE` (§6.2; `edit` too). When the store was below 3 before and is 3 after, the existing **schema notice** (`DESIGN.md` §6; `main.rs:66-71`, which today fires for 1 to 2) also prints once on standard error: `noted: the store is now schema 3; versions of noted before this one can no longer open it` | **no** |
| `noted repo edit ITEM [RID] [--address A] [--branch B \| --no-branch] [--title T] [--note N]` | `ops::edit_repository`; an address or branch change prints `the pin was dropped; noted repo update pins again` | no |
| `noted repo clone ITEM [RID] [--depth N] [--max-size SIZE] [--batch \| --interactive]` | §7.2 | yes |
| `noted repo update ITEM [RID] [--to COMMIT] [--batch \| --interactive]` | §7.3 | yes |
| `noted repo status ITEM [RID]` | §7.1; local calls only, **never the network**; with no clone it runs no git at all | local |
| `noted repo path ITEM [RID]` | prints `D` and nothing else; exit 1 and `no clone on this device (noted repo clone …)` when absent. Runs no git | no |

There is no `noted repo remove`: **`noted unlink ITEM RID`** removes any resource, and for a
repository prints `removed repository TITLE; a clone on a device stays there` (§7.7). `noted
show` lists a repository as `repo`, its address, `branch main`, `pin 4f0b6a5`. `noted link`
stays for http(s) links (an SSH address given to it is refused with `use noted repo add`).

**Output** (every stored value and every line of git passes `clean_line`, §6.7):

```
$ noted repo clone 01JFX… r4m7qa
cloning git@example.org:team/noted_rs.git (main) into .noted/repos/01JFX…-r4m7qa
Receiving objects: 41% (410/1000)
cloned at 4f0b6a5 (main); pinned 4f0b6a5

$ noted repo status 01JFX…
repository r4m7qa  noted source
  address  git@example.org:team/noted_rs.git
  branch   main
  pin      4f0b6a5e2d1c93a87b6e5d4c3b2a190807f6e5d4
  clone    /…/.noted/repos/01JFX…-r4m7qa
  state    behind the pin by 3 commits: another device pinned a newer commit; noted repo clone moves this one
```

In batch mode on a terminal the progress is one line that is rewritten (`\r`); not on a terminal,
one line per 10 % and at most one a second. In interactive mode git writes its own progress.
`--max-size` takes `500M`, `8G` (up to 64 GiB) and replaces `CLONE_MAX_BYTES` for the command.

**Exit codes:** `0` the command did what it was asked (including `already at the pin` and `pinned
… not moved`, which say what they did on stdout); `1` it failed or refused (a sentence on stderr
as `noted: error: …`, the form of `main.rs:201`); `2` a usage error (clap). No other. A script
that wants to know whether a clone is at its pin reads `status`.

**`noted doctor`** (`cmd/doctor.rs`) adds, and runs no git (R1): a **problem** for a stored value
that fails its check (`items/….md: resources[0].git: the address has a user name or password`,
the second class, §3.3), **a problem of the second class for a `git_ref` or `git_pin` on a resource
that has no `git`** (R170-9, §3.3 rule 6; the item is not level 3 and nothing refuses it) and, for
the schema, the line of §4.3; a **note** for each directory of
`.noted/repos/` that no resource names (`…/repos/01JF…-zzzzzz is not named by any resource; remove
it with rm -r if you do not want it`) and for each `.new-*` left by an interrupted clone. The exit
code of `doctor` is what it is.

## 10. The TUI (D53; WP-177a, WP-177b)

### 10.1 The panel

A repository is a row of the Resources panel, drawn with `widgets::panel::Panel` and the theme
(no new colour, no reversed cell; `ui.ascii` and `NO_COLOR` as for every row):

```
╭ Resources 2 ─────────────────────────────────────────────────────────────╮
│  link   Design notes                                       example.org   │
│  repo   noted source                                       example.org   │
│         git@example.org:team/noted_rs.git  main                          │
│         pin 4f0b6a5 · clone on this device · s checks it                 │
╰──────────────────────────────────────────────────────────────────────────╯
```

The third line is **built without git** (R1): the pin from the item, and `clone on this
device` or `no clone on this device · c clones it` from `Snapshot.clone_dirs` (a `readdir` of
`.noted/repos` that the worker's snapshot makes, §8.2; it is the same call that `doctor` makes).
After an `s`, `c` or `u` in this session the line shows the state sentence of §7.1 instead, with
`(checked just now)` until the next reload of the item (not counting the reload that the finished
job itself asks for). The row's kind word is `repo`. A
stored value that fails its check is drawn as text with `this address fails its check: …` and no
action but `r`, `e` and `d` is offered.

### 10.2 Keys

The panel decides (the routing of §9 "Keys (v1.2)"); each key is an entry of the command section
only while its `offers` is true; each request carries the item's hash as drawn:

| Key | Does | Request |
|---|---|---|
| `g` | add a repository: prompts for the address (`#BRANCH` allowed; the label says "no password or token in the address"), then the title (empty: none); for an `http://` address the message that says it was added ends with `HTTP_NOTICE` (§6.2; `r` too) | `OpRequest::AddRepository` (`ops::add_repository`) |
| `r` | edit the selected repository: the address (with `#BRANCH`, prefilled), then the title | `OpRequest::EditRepository` (`ops::edit_repository`) |
| `c` | clone, or bring an existing clone to the pin (§7.2) | `Effect::Git(GitRequest::Clone)` |
| `u` | update: fetch and pin the tip (§7.3); asks first: `fetch REF and pin its tip? (y)`, because it writes the pin | `Effect::Git(GitRequest::Update)` |
| `s` | the state of the clone (§7.1; local only) | `Effect::Git(GitRequest::Status)` |
| `p` | copy the path of the clone (OSC 52) | `Effect::Copy` |
| `y` | copy the command `noted repo clone ITEM RID`: how the same clone is done where git may ask for a password | `Effect::Copy` |
| `e`, `d` | edit the note; remove (asks: `remove repository TITLE? A clone on a device stays there.`), as for any resource | `OpRequest::SetResourceNote`, `OpRequest::RemoveResource` |

`x` and `o` are not offered on a repository (`offers` false: no archive; M12 has no web address).
The empty panel reads `No resources. a adds a link, g a repository, f attaches a file.` The
keys are added to `keymap::BINDINGS` by WP-177b, which checks them against the existing ones
(`s` means "save a copy" on a file and "state" on a repository: the panel's `offers` tells them
apart, as it does for `x`).

### 10.3 The worker, progress, cancel, and a password

* **A worker of its own.** `Worker::spawn` (`worker.rs:782`) runs one thread and its jobs one
  after the other: a 20-minute clone would stop every save behind it. `noted-tui/src/gitjob.rs`
  (new) holds `GitWorker`, a second thread that takes one `GitRequest` at a time. `Effect::Git(Box<GitRequest>)`
  starts it, `Effect::CancelGit(u64)` sets the job's `Cancel`, and the answers are `Msg::GitProgress(id, String)`
  (cleaned lines, at most ten a second), `Msg::GitDone(id, Result<GitReport, GitFailure>)`. **A second
  press while a job runs** says `git is busy (Esc stops it)`; one job at a time, because two
  would fight for the same disk and the same patience.
* **Nothing at start.** `update` never produces `Effect::Git` for `Msg::Tick`, `Msg::Reloaded`, the
  opening of a view or of an item, a sync result or a paste: only the keys above do (R1). A test
  drives all of those with a `FakeGit` that panics when called.
* **Progress and cancel.** The status line shows `cloning example.org:team/noted_rs.git: Receiving
  objects 41%`; `Esc` with the panel focused cancels (a prompt, an editor or a pop-up gets
  `Esc` first, as everywhere), and the command section has `Stop git` whenever a job runs, so it
  can be stopped from another view. A stopped clone removes `.new-ITEMID-RID` (§5.3) and says
  `stopped; nothing was kept`.
* **The result.** `GitDone` shows the report in the status line (`cloned at 4f0b6a5 (main);
  pinned`), asks for `Effect::Reload` after every finished `c` or `u` (as built, WP-177b), and stores the `CloneState` of
  the answer in the view's state. A stale pin write reloads the item and says `changed meanwhile;
  nothing was written; press u again`.
* **A password while the TUI owns the terminal.** git never asks: the child has stdin
  `/dev/null`, `GIT_TERMINAL_PROMPT=0`, empty askpass variables and `ssh -o BatchMode=yes`
  (§6.3), so nothing is written to or read from the TUI's terminal. The failure is the
  sentence of §6.9, ending in the command, and **`y` copies that command**. *Rejected:* suspending
  the TUI to give git the terminal (the editor does it for `$EDITOR`, `Effect::Edit`: it works,
  but a clone that is the user's one long command for minutes is better in a shell, and one path
  with one behaviour is simpler to test) — offered as Q46 if the owner wants it.

### 10.4 Looks

Snapshots `item__repository_*` (with, without a clone dir, after a state, after a failure, with a
stored bad address) at 160×45 and 120×40, with colour, `NO_COLOR` and `ui.ascii`; 80×24 and
40×12 only that every row and key is reachable. The wireframe above is the intent, not a
snapshot.

## 11. The browser (D53; WP-178)

### 11.1 What it can and cannot know (R6)

**The server runs no git, contacts no address, and sees no clone** (`noted-server` does not
depend on `noted-git`, §8.1). The browser can show **what is stored**: the address, the branch
or tag, the pin, the title and note. It cannot know whether a clone exists on any device, where,
at which commit, or whether it is clean: those are facts of a device, never written to the store
(R2). The card says so in one sentence, always:
`Clones are made on a device with noted; this page cannot see them.`

### 11.2 The card, the forms, and the routes

The Resources section gets "Add repository" (a pop-over from `pages::layout::pop`, with its own
form carrying the item's `hash`; **the hint under the address field says
"an http address is not encrypted: use https if the host has it" (always: the page cannot know what will be typed), and a card whose address is `http`
shows `HTTP_NOTICE`**, §6.2) beside "Add link" and "Attach file". A repository's card
(`data-repo`, the resource id as value):

* the label `Repository`, the title (else the host and path of the address), Edit and Delete
  (Delete's confirmation: `Remove this repository from the item? A clone on a device stays there.`);
* the address as text, `branch main` (or `default branch`), and `pinned 4f0b6a5` with the full id
  in a `title` attribute, or `not pinned yet`;
* **the command that makes a clone**, `code[data-clone="noted"]`: `noted repo clone 01JFX… r4m7qa`
  (`Repository::clone_command`; the full item id, so it is unambiguous), and under a
  `<details>` **Without noted**, `code[data-clone="git"]`: ``git clone --branch='main' -- 'git@example.org:team/noted_rs.git' 'noted_rs' && git -C 'noted_rs' switch --detach -- '4f0b6a5…^{commit}'``
  (`Repository::git_command`: `clone_address()`, the folder name from the last path segment
  without `.git`, else `repo`; the branch part only with a reference, the `switch` part only with
  a pin; **every value in single quotes, a `'` in a value written `'\''`** by `shell_quote`);
* a Copy button per command (`data-copy="noted"` or `"git"`), a script gesture that copies the
  text of `[data-clone="…"]` in the same `[data-repo]` (`js/ui.js`; absent without the script:
  the text is selectable);
* the note; **no Open** (there is no web address in M12), no Archive, no download.

A card whose stored address, branch or pin fails its check (§3.3) is drawn with the value as
text, `this address fails its check: …`, **no `code[data-clone]`, no Copy**, and Edit and Delete as
usual (D21: reading is tolerant, and a command is never built from a value that failed).

**Routes** (`pages/repositories.rs`, new): `POST /items/{id}/repositories` (add: fields
`hash`, `address` — a `#BRANCH` is allowed —, `branch`, `title`, `note`) and `POST
/items/{id}/repositories/{rid}` (edit: `hash`, `address`, `branch`, `title`, `note`); both go
through `ops::add_repository` and `ops::edit_repository`; **delete is the existing
`POST /items/{id}/resources/{rid}/delete`** (`remove_resource` works for every kind). A `#` in the
address and a different filled `branch` is a 422 `two branches given`. A stale save (409) and invalid
input (422) draw the item page again with the pop-over open, the typed text and `data-unsaved`,
the way the link's pop-over does; every action is a form and works without a script; the Edit
pop-over says `Changing the address or the branch removes the pin.` **There is no route that
writes a pin** (R6). Page handlers call `AppState::blocking`; the page renders its Markdown
within one `render::page_budget()` as every page does.

**Hooks** (§10.3 "Hooks of M12", names and meanings frozen from WP-178's first commit): `data-repo`
(the card; the resource id), `data-clone` (the `code`; the value `noted` or `git`), `data-copy` (the
button; the same value names which command), `data-pin` (the element that holds the pin's text).
The M11 hooks `data-repo`, `data-clone` and `data-copy` are *redeclared* here with these meanings; no
code ever used the M11 ones (`grep -rn 'data-clone\|data-copy' crates` finds nothing).

### 11.3 Looks

`shots.mjs` on a copy of `store-v12` with a repository added by `ops::add_repository`: a card with
every part, a card with no pin, a card with a stored bad address, the Add and Edit pop-overs
open, **Without noted** open; at 1280 and 1920 px, light and dark, 900 and 1100 px; 390 and 320 px
only that every action is reachable. Safari and Firefox are not run (Q13).


## 12. Tests (D53)

**No test needs the network or a terminal.** Four layers, each for what it can show, and one more case for a file that is not `noted-git`'s (item 5).

1. **Pure tests** (`noted-core`, no process): the address table of §6.2 (every accepted form and
   each refusal with its sentence, including the three ssh-host forms of E3, `file://`, `ext::`, a
   path, `git://`, a credential, a leading `-`, control characters, over-long values); `check_ref`
   (also a name of exactly 40 and of 64 hex digits, refused) and `check_pin`; `http://` is
   `Ok(AddressKind::Http)` and `HTTP_NOTICE` is one line with no full stop at the end and none of the
   characters that `clean_line` removes; `RepoInput::parse` (first `#`); `clone_address` (the GitHub form);
   `shell_quote` (a value with `'`, a space, `$(…)`, a newline, a leading `-`: the quoted text
   read back by `sh -c 'printf %s ARG'`, **a test that runs `sh`**, which every CI has);
   `clone_dir_name`; the three merge rules; the format round trip and the byte order; the
   classifier (§4.2). The **cross-check with real git** is the one pure test that runs a
   process: every accepted ref also passes `git check-ref-format --branch`, and every refused
   ref of the list of E11 is refused by ours (the other direction is not claimed).
2. **Fake-runner tests** (`noted-git`, and the CLI's and TUI's through it): `FakeGit` returns a
   queue of answers and records every `GitCall`. They assert **the argument vectors as lists**
   (§6.4 C0 to C10, in order, with `--`, with the `HARDEN` list), the environment (§6.3, and
   that a variable of the caller such as `GIT_DIR`, `GIT_SSH` or `GIT_EXEC_PATH` is **not**
   passed), the mode (batch or interactive), the timeout of each call, **that every call recorded by any
   action is one of C0 to C10 and nothing else: the subcommand is one of `--version`, `clone`,
   `rev-parse`, `fetch`, `switch`, `status`, `config`, `for-each-ref`, `merge-base`, `rev-list`,
   and a `config` call has exactly the vector of C6 (`--local --includes --get-all -z remote.origin.url`), so a
   later change that adds a write of the configuration or a `push` fails here (R4 says "`config`
   with a write", and C6 is not one)**, the order of actions
   (§7.2, §7.3), the one `pin_repository` call and its `Expect::Hash`, a stale write, a failure
   of each call with the sentence of §6.9, the cleaning of a line (§6.7: ESC, OSC, 8-bit CSI,
   bidi controls, `\r` progress, over-long), `choose_mode`, `GitArg::value` refusing a leading
   `-`, and **the R1 tests**: a `FakeGit` that panics when called is driven through `Store::open`,
   a sync round against a test server, `noted doctor`, `noted show`, every page of the server,
   and the TUI's `Tick`, `Reloaded`, view changes, item opening and pastes; none calls it.
3. **Real-`git` tests** (`noted-git/tests/real_git.rs`; a local bare repository and a work clone
   in a temporary directory, made with `git` itself, **no network**): `RealGit` runs clone,
   fetch, switch and status against it. *How an address can be local without opening `file://` to
   users:* the address of the test is `https://example.org/team/repo.git`, which passes
   `check_address`; the temporary `HOME` holds a `.gitconfig` with
   `[url "file:///TMP/src.git"] insteadOf = https://example.org/team/repo.git` (E18: git
   keeps `remote.origin.url` as typed), and the test builds its runner with
   `RealGit::for_tests(TestSetup { home, extra_protocols: "file" })`, which adds `file` to
   `GIT_ALLOW_PROTOCOL` **for that value only**. `for_tests` is a public function with a name that
   says what it is; a test of `noted-git/tests/boundary.rs` reads the sources of `noted`
   and `noted-tui` and fails if either names it, and another asserts that `RealGit::new()` gives
   exactly `http:https:ssh`. The same file shows that **without** `for_tests` the same clone
   fails with `transport 'file' not allowed` (E2/E18). The tests show: a clone at the tip and
   at an older pin (`switch --detach`), `update` with a new commit in the source (the pin moves,
   HEAD moves), an annotated tag, a branch and a tag with one name (§6.4), a missing ref (F2: the
   pin stays), a clone with a hostile `.git/hooks`-bearing **template** and with a repository
   whose own config sets `core.sshCommand` and `core.fsmonitor` to a script that writes a marker
   file (E4, E5: **the marker is not written**), a hostile `.gitmodules` (E6: nothing runs, no
   directory for the submodule), a source that prints control characters in `remote:` lines (Z2:
   the text that `noted` returns has none), a killed clone (E17: `.new-ITEMID-RID` is removed
   and no `git` child is left, checked by the process group), a timeout of 1 s against a
   `uploadpack` that sleeps (the same), a cancel, a clone that grows past a size limit of a few
   KiB, a dirty tree (`update` pins and does not move), **a bisect (`BISECT_LOG`), a stopped rebase
   (`rebase-merge/`) and a merge in progress (`MERGE_HEAD`): `update` pins, HEAD stays, the sentence
   names the operation, and no C4 is among the recorded calls (§7.3a, R170-6)**, a detached HEAD on no ref (does not
   move, **also when only `refs/stash` or `refs/bisect/*` holds the commit**, §6.4; a second
   `update` and a `clone` whose pin came by C3b **do** move `noted`'s own detached HEAD, and a
   commit made on top of it is refused), **an ignored file and an ignored directory that the
   target commit tracks (still there after `update` and after `clone`: `nothing was moved`, the
   pin of `update` written; the cases of §7.3a rows 1 and 2), an untracked file in the way, an
   unreadable directory (C5 prints `Permission denied` and exits 0: not moved)**, `origin` that is
   not the address (`elsewhere`), and two processes on one clone (the lock). **These tests need `git` 2.30 or newer on `PATH`**: CI has it, and a test fails with
   the sentence `these tests need git 2.30 or newer on PATH` where it is missing (an `#[ignore]`
   would hide the one layer that shows the hardening works). Two more cases of this layer: **a
   branch of the clone named like the 40-digit pin** (made with `git branch PIN HEAD~1`; `update
   --to PIN` and `clone` still land on the pin, not on the branch's commit: C4's `^{commit}`), and
   **`for-each-ref refs/remotes` is the same before and after `update`** while `refs/noted/tip`
   moved (`--refmap=`).
4. **Command and page tests**: `noted repo` through the binary with a **fake `git`**: a shell
   script that the test writes first on `PATH`, which appends its argument list and a few
   variables to a file and answers like the cases of §6.9 (the script is a test fixture and runs
   no network); it shows that `git` is found by `PATH`, the argument vectors, the exit codes, and
   that `noted repo path` and `repo status` without a clone run no `git` (the file stays empty).
   The browser's tests are `tower::oneshot` requests as for every page.

5. **The store's watcher** (`noted-core`, WP-174a; §5.1a): `watch_plan` on a root that has `items/`,
   `workflows/`, `blobs/` and `.noted/repos/A-B/.git/objects/ab/` returns exactly the root with
   `NonRecursive` and the three directories with `Recursive`, in that order, and the closure that
   says "is a directory" is asked about those three names and nothing else (a recording closure);
   with `workflows/` absent it returns three entries; `needs_scan` has today's truth table (true for
   the root, `noted.toml`, `items/…`, `workflows/…`, `blobs/…`; false for `.noted/index.json`,
   `.noted/repos/A-B/.git/HEAD`, `README.md` and a path outside the root; first written and run
   against the **present** code, so that it shows nothing changed); a real watcher on a temporary
   root: files and directories made under `.noted/repos/` give **no wake** in 2 s and a write under
   `items/` gives one within 10 s, and a `workflows/` made after the start is watched after the
   next scan; on Linux only (`#[cfg(target_os = "linux")]`, not run on macOS, and the report says
   so) the `inotify wd:` lines of `/proc/self/fdinfo/*` do not grow when 200 directories are made
   under `.noted/repos/` and grow when 20 are made under `items/`.

**`#[ignore]`d, each with its reason:** `network_clone` (`#[ignore = "needs the internet and the
repository named by NOTED_TEST_REPO"]`: an https clone of a repository the owner names, then
`update`; it exists so that the one thing no other test shows, a real transport, can be run by a
person), and the v1.2 compatibility case (§4.3: run the older binary on a schema 3 store,
`NOTED_V12`, `#[ignore = "requires NOTED_V12 …"]`, as `NOTED_V11` is today). Nothing else.

The cases per package are the cases of `DESIGN.md` §11 "Repositories (M12)"; each package's Accept
names them.

## 13. Upgrade and migration

**What a present store needs: nothing.** A store of schema 1 or 2 opens, syncs and shows exactly as
before in an M12 build (the code `required_schema` knows no key of level 3 in any file that exists
today). The first `noted repo add` (or a browser or TUI add) raises `noted.toml` to 3 **in the same
batch** (§4.1), so the migration is one number, written atomically with the first repository, and
**nothing is lost or converted**: every other byte of every file stays. A store that never gets a
repository is never raised. There is no downgrade command (a store at 3 with no repository left
can be lowered by hand; `doctor` says so, §4.3).

**The order of upgrade** (the owner runs older preview builds and an older `noted serve` on real
stores today): (1) every `noted serve` and every device that syncs with it runs an M12 build; (2)
then the first repository is added. If the order is broken the failures are plain and lose
nothing: an M12 client at schema 3 against an older server says `the local store has schema 3;
the server supports up to 2; update the server` and sends nothing; an older client against a
schema 3 server says `the server answered 400: this store has schema 3; update noted to sync it` (§3.4);
an older
build that opens the store says `the store has schema 3; this version of noted supports schemas 1
and 2`. **What nothing fences:** an older *process that is already running* on a store when an M12 build
raises it has read the schema at its start. It reads an item with a repository as unreadable
(`read_resource` fails with `missing resources[0].url`, `item.rs:743`: a repository has no `url`
and no `file`), reports it as damage, cannot change it (`OpError::Unreadable`) and cannot write a
repository; it can still write other schema 2 files that are valid for it. That is why the README
says *stop every older process before the first repository*; nothing is lost in either case.

**The words** (WP-179 writes them in the README, "Upgrading to schema 3": three sentences; WP-171's
merge message and the message that hands the owner preview 1 say it first):

> Adding the first repository to a store raises it to schema 3. Before you do, run this version of
> noted on every `noted serve` and every device that syncs with it, and stop older `noted`
> processes: an older version refuses a schema 3 store with a plain message and changes nothing,
> and cannot sync with it. Nothing else is converted and nothing is lost; `noted doctor` says which
> schema a store has.

**What the message of preview 1 must tell the owner** (the orchestrator's text): the order above;
that `noted repo add` is the step that raises his store (and so should be tried on a **copy** of the
store first: `cp -R STORE STORE-copy`, then `noted --store STORE-copy repo add …`); that opening,
syncing and `doctor` never raise it; that `git` runs only on `noted repo clone` and `update`; where
the clone is and how to find it (`noted repo path`); that the clone is not synced; and Q43 to Q51.

## 14. What M12 unfreezes and lifts, item by item (`DESIGN.md` §3 "Changed (M12)")

*Unfrozen* (declared by the package named; a package that needs more stops and reports):

| What | By |
|---|---|
| the crate `noted-git` (a workspace member: `crates/noted-git/{Cargo.toml,src/…}`, one dependency line in `crates/noted/Cargo.toml` and in `crates/noted-tui/Cargo.toml`, one package line in `Cargo.lock`; **no external crate is added**) | WP-174a |
| `noted-core/src/repository.rs` and its `pub mod` line in `lib.rs`; the eleven constants of `limits.rs` of §3.6 (and a twelfth, `CLONE_MAX_SIZE_CEILING`, lifted for the second fix of WP-174a) | WP-172a |
| `Resource::{git, git_ref, git_pin}`, `Resource::kind`, `ResourceKind`, `Resource::repository`, `Item::needs_schema_3`, `config::SCHEMA = 3` and the schema levels of `store::required_schema` | WP-171, WP-172b |
| `ops::{add_repository, edit_repository, pin_repository}` with `NewRepository`, `RepositoryPatch`, `PinChange` | WP-173 |
| the routes `POST /items/{id}/repositories` and `POST /items/{id}/repositories/{rid}`; `pages/repositories.rs`; the hooks `data-repo`, `data-clone`, `data-copy`, `data-pin`; the lines of `css/item.css` and `js/ui.js` | WP-178 |
| `noted repo` (six subcommands), `cmd/repo.rs`, the lines of `cmd/{doctor,items}.rs` | WP-176 |
| `noted-core/src/store/watch.rs` (the paths the store's watcher watches, §5.1a; no public item) and `noted-core/tests/watch.rs` (new) | WP-174a |
| `OpRequest::{AddRepository, EditRepository}`, `Effect::{Git, CancelGit}`, `Msg::{GitProgress, GitDone}`, `gitjob.rs`, the keys of §10.2 | WP-177a, WP-177b |

*Lifted from the M9 and M10 "frozen" rules:* (1) the stored format: the keys `git`, `git_ref`,
`git_pin` of `[[resources]]` (WP-172b); (2) `store::required_schema`'s classifier (levels),
`ops::schema` and `config.rs`'s constants, and the engine sites of `noted-sync` that name "schema 2"
(WP-171); (3) **§4.7**, which the M11 rule said no package edits: WP-170 edits it (the bullet "Git
resources (M11, D48)" is replaced by "Schema 3 and repositories (M12, D50)"); no package edits it
again; (4) a new crate and its lock line (WP-174a); (5) **`noted-core/src/store/watch.rs`**, a file that no package of M9 to M11 touched and that M9's freeze closed: the paths it watches, and only those (§5.1a, WP-174a; Q51). **Not lifted:** no external dependency, no
fixture (the repositories of the tests are made by `ops::add_repository` on a copy of `store-v12`),
nothing of `js/core.js`, the CodeMirror bundle, no other route, hook, `Cargo.toml` or
`Cargo.lock` line.

## 15. The packages

Details and Accept lists are `docs/PLAN.md` M12. Hours are agent hours of one worker.

| WP | Title | Tier | h | Waits for | Second review |
|---|---|---|---|---|---|
| 171 | Schema levels: schema 3 is a number and a classifier line | H | 6 | this design | yes (what an older build does; sync refusal) |
| 172a | The pure part: checks, limits, `repository.rs` | H | 6 | this design | yes (an address that must never become an option) |
| 172b | The stored format and its merge | H | 7 | 171, 172a | yes (a stored format; merge) |
| 173 | The three ops | M | 6 | 172b | no |
| 174a | `noted-git`: calls, environment, clean text, `FakeGit`; **and the store's watcher** (§5.1a) | H | 6 | 172a | with 174b |
| 174b | `noted-git`: `RealGit`, supervision, real-git tests | H | 7 | 174a | yes (processes; hostile repositories) |
| 175 | `inspect`, `clone`, `update` and their one write | H | 8 | 173, 174b | yes (what `noted` does to a clone) |
| 176 | `noted repo` and `doctor` | M | 6 | 175 | no |
| 177a | TUI: the panel, add, edit, copy | M | 5 | 173 | no |
| 177b | TUI: the git worker, keys, progress, cancel | M | 7 | 175, 177a | no |
| 178 | The browser: card, forms, hooks, copy | H | 8 | 173 | yes (an address typed by a user; no git) |
| 179 | README and the last look | M | 4 | 176, 177b, 178 | no |
| 180 | The browser suite's `repo.*` cells | M | 6 | 178 | written by a model that wrote none of 178 |

**Order** (two to three workers; the files of a wave are disjoint):

```
wave 1  WP-171 | WP-172a
wave 2  WP-172b | WP-174a
wave 3  WP-173 | WP-174b
wave 4  WP-175 | WP-178 | WP-177a            (WP-178 and WP-177a need no git)
wave 5  WP-176 | WP-177b                      → preview 1 after WP-176
wave 6  WP-179 | WP-180                       → preview 2
```

**Preview 1** (after WP-176): the owner can add a repository and **clone and update it from the
command line**: `noted repo add | edit | clone | update | status | path`, `doctor`, schema 3, and
whatever of the browser (WP-178) and the TUI panel (WP-177a) is merged. The critical path is 6 +
7 + 6 + 8 + 6 = **33 agent hours** after this design (about 35 with the waves' longer package),
plus the orchestrator's reviews between waves; WP-174a and WP-174b, WP-178 and WP-177a run beside it. I do not see a shorter
way to a *clone* from the command line: it needs the format (172b), the one write (173), the
actions (175), and the commands (176). **Preview 2** (after WP-180) is everything, and the
README. Between wave 2 and wave 3 `Resource` can carry the three keys and no op writes them: a
store with a repository by hand edit shows it as a repository in the core and as a link with no
address in the front ends (a window in which no preview is cut). Total **82 hours**; with three
workers about 41 hours of waves (35 to preview 1). WP-174a carries the watcher (1 of its 6 hours)
rather than WP-171, which gates WP-172b on the critical path: 172a → 174a → 174b is 6 + 6 + 7 = 19
hours, as 172a → 172b → 173 is 6 + 7 + 6, so the path stays 33 hours. **The other changes of fix
round 1 are inside the sizes, not added to them:** the flag for an operation in progress (R170-6:
six `symlink_metadata` calls and a sentence, about half an hour of WP-175), the `http://` notice
(R170-8: one constant and one line in each of WP-176, WP-177a and WP-178, about half an hour
between them), the stray-key diagnostic of `doctor` (R170-9: a scan of `extra` in WP-176), the
four patterns of C7 and `--no-overwrite-ignore` and `--refmap=` (R170-1, R170-2, R170-10: argument
vectors that WP-174a and WP-175 write anyway). This is an estimate, not a measurement.

**Shared files, in order** (`PLAN.md` M12 has the full table): `noted-core/src/{item,store/mod}.rs`
WP-171 (the schema lines) → WP-172b (the classifier's level 3, the format); `noted-core/src/ops.rs`
WP-172b (the lines that build a `Resource`: the three keys as `None`) → WP-173 (the three ops); `noted-core/src/limits.rs` and `repository.rs` WP-172a; `noted-core/src/store/watch.rs` and `tests/watch.rs` WP-174a alone;
`noted-tui/src/{app,keymap,worker}.rs` WP-177a (the two `OpRequest` arms) → WP-177b
(`Effect::Git`, `Msg::Git*`, the keys); `noted-tui/src/views/item.rs` and its snapshots WP-177a →
WP-177b; `noted-server/src/{lib,app,assets}.rs` WP-178 (its lines only); `crates/noted/src/cli.rs`
and `cmd/{doctor,items}.rs` WP-176; `README.md` WP-179; `docs/DESIGN.md` this design, then a tier H
package only where tier H allows.

## 16. Questions for the owner (`DESIGN.md` §12, Q43 to Q51)

Most important first. None repeats an answer already given (Q30, Q31, and the four of
`ui-feedback-2.md`).

| # | Question | Default | The other answer costs |
|---|---|---|---|
| Q43 | `OWNER/REPO` (the GH CLI form): clone from GitHub over HTTPS always, or run `gh repo clone` when `gh` is on `PATH`? | **HTTPS always** (§6.2) | `gh` path: about 3 hours in WP-175 and a second set of tests that I could not run here (no network); the protocol becomes a setting of each device, so two devices can have different `origin`s for one reference |
| Q44 | Where does a clone live? | **`STORE/.noted/repos/`** (§5.1): found beside the store, one hidden directory | A user-data directory (`~/.local/share/noted/repos/STORE-ID/…`): safe from a store that a file-sync tool (iCloud, Dropbox) copies, harder to find, and it needs no change of the store's watcher (Q51); about 2 hours in WP-175 and WP-176 (the store id, the path of `doctor`'s notes). The default costs 1 hour of WP-174a for the watcher (§5.1a) and a store folder that a sync tool copies |
| Q45 | Full history by default? | **Full clone** (§6.6); `--depth N` on the CLI for one device | Shallow or blobless by default: a pin older than the tip cannot be restored on a shallow clone; blobless makes `switch` need the network (breaks R1's line between local and net calls) |
| Q46 | When git wants a password in the TUI: copy the command (`y`), or suspend the TUI and give git the terminal? | **Copy** (§10.3) | Suspending: about 3 hours in WP-177b (as `Effect::Edit` does for `$EDITOR`); a clone becomes a sequence the TUI cannot show progress for |
| Q47 | Does deleting a repository resource delete the clone? | **No**, as for files (Q23; §7.7) | Yes: a synced delete from another device would remove work on this one; refused by R1 and R2 unless the owner insists |
| Q48 | An Open button for the repository's web page? | **None** in M12: the address is shown as text | `git_web` again, or derived for `OWNER/REPO` and `https://github.com/…`: about 3 hours in WP-172b and WP-178, one more key to merge |
| Q49 | Do the user's own `filter.*` programs run on a remote repository's content during `clone` and `update`? | **Yes**, as in their own `git clone`; `noted` does not read `.gitattributes` and `GIT_LFS_SKIP_SMUDGE=1` keeps git-lfs from downloading (§6.5) | No: either read the `.gitattributes` of the fresh clone and pass `-c filter.NAME.{smudge,clean,process}=` per name (a two-step clone with `--no-checkout`, a parser of `.gitattributes` in `noted-git`; not designed, a guess of 5 hours in WP-174b and WP-175), or drop `HOME`'s configuration with `GIT_CONFIG_GLOBAL=/dev/null` (1 hour, and the user's proxy, credential helper, `insteadOf` and git-lfs configuration are lost: a clone behind a proxy or a private repository then fails) |
| Q50 | Is an `http://` address refused, as `git://` is? | **No**: it is accepted with one line of notice at every place that writes it (§6.2); an intranet mirror or a lab server is `http://` | Yes, refused with `use https://` (one row of the table of §6.2, one sentence, the tests of the three front ends: about half an hour in WP-172a); an intranet mirror without TLS cannot be added; no credential helper can send a password in the clear to an address that `noted` stored, and no pin comes from a man in the middle over plain HTTP |
| Q51 | May WP-174a change `noted-core/src/store/watch.rs` so that the store's watcher does not watch `.noted/` (§5.1a)? | **Yes**: the root without recursion, `items/`, `workflows/` and `blobs/` with it, nothing under `.noted/`; about 1 hour in WP-174a; no Linux cost for a clone | No: the file stays closed, a clone costs a watch per directory on Linux (read in notify's source, not measured), a full `max_user_watches` turns live refresh into polling, and Q44's default should become the user-data directory (about 2 hours in WP-175 and WP-176) |
