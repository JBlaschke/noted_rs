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
  `commit`, `merge`, `rebase`, `pull`, `reset`, `clean`, `stash`, `gc` or `config`.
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
* `git-lfs`, credential helpers (`osxkeychain`, `gh auth git-credential`), `maintenance.auto`,
  `gc.auto`, `GIT_LFS_SKIP_SMUDGE` (named from the git and git-lfs documentation, **not tried**;
  `-c gc.auto=0 -c maintenance.auto=false` I only saw accepted without error: X6).
* Any git other than 2.54.0, and any Linux git (the lab is macOS).
* Symlinks and device names inside a hostile repository (git's own `verify_path` and
  `core.protect*`), Windows.

