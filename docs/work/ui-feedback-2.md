# Owner's feedback, round 2 (2026-12-24)

Given by the owner while using the previews of M10 (`target/preview-b4/`, `98aaa18`; b5, `f1bb903`,
was offered the same day). The text below is the owner's, unedited, with one exception: the example
address holds an access token of a third party in two places (the path segment after `/p/`), which
is replaced by `REDACTED` here; no file of the repository holds it. It is the input of M11; it is
not a contract.

## The message

> I would like to request some additional features:
> 1. Expand the resource types (in addition to files, and links) to include git repos
> 2. In the TUI show the DAG in the todo preview
> 3. Add the ability to add an ad-hoc workflow (i don't know if i want to call it that out -- or
>    rather to consdier the current "workflows" more like "canned workflows"): i.e. add a workflow
>    editor to the todo editor, and that workflow will be only a part of that particular todo (so
>    you don't need to keep a huge todo list)
>
> Some fixes based on the corrent todos:
> 1. In the browser the editor that lets you change the location of the item's parent is a bit
>    janky -- wouldn't a tree browser be better? Also the current view gets mangled for long
>    titles/deep nesting
> 2. I had some trouble adding links (as resources) which are very big. My workaround is to copy
>    "clean link" out of brave. E.g.:

```text
https://cloud.oracle.com/scientific-discovery/molecular/workflows?region=uk-london-1&configoverride=%7B%22features%22:%7B%22env%22:%22preprod%22,%22scientific-discovery-platform-enabled%22:true,%22inputConfigUrl%22:%22https://objectstorage.us-phoenix-1.oraclecloud.com/p/REDACTED/n/bmc_udx/b/previews/o/plugins/scientific-discovery-platform/Jeppe_demo/config.json%22,%22localUrl%22:%22https://objectstorage.us-phoenix-1.oraclecloud.com/p/REDACTED/n/bmc_udx/b/previews/o/plugins/scientific-discovery-platform/Jeppe_demo/en.json%22,%22enable-maui%22:true,%22use-new-experiences%22:true,%22check-redwood-ready-status%22:false,%22console-redwood-plugins%22:%22scientific-discovery-platform%22,%22compatMode%22:%22false%22,%22cliVersion%22:%224.1.14%22%7D%7D
```

The address is 753 characters long here (the two tokens were 64 characters each).

## Also said by the owner since round 1

* 2026-12-21, as the commit `a6e8465` on `main`: the `--measure` cap (76 ch) on rendered Markdown is
  removed; prose uses the width of its column.

## What the orchestrator found before planning (2026-12-24, at `98a5701`)

These are readings of the code, to be checked by each package's author; they are not the contract.

* **Fix 2 (big links).** No limit on an address exists (`limits.rs` has none; a 578-character
  percent-encoded address is accepted by `noted link`). What is refused is the spelling: `is_http_url`
  (`noted-core/src/item.rs` ~809) refuses a space and each of `\ < > " ` { } | ^` after `://`, so an
  address as a browser's address bar shows it (`…configoverride={"features":{…}}`) answers
  `resources[N].url: expected an absolute HTTP or HTTPS URL`, and the same address percent-encoded
  ("copy clean link") is accepted. The owner has not yet said which front end refused and what it
  showed; a second cause (a paste in the TUI's prompt, the look of a long address) is not ruled out.
* **Feature 2 (the graph in the TUI's preview).** `views/items.rs` ~1928: the preview draws the stage
  graph only in the wide layout and only for a todo that has a parent or children in the tracker;
  every other todo gets the list of its stages.
* **Feature 3 (a todo's own workflow).** A todo already holds its own copy of its stages
  (`[[todo.stages]]` with `needs`), and `ops::edit_stages` adds, renames, moves, removes and links
  them; the browser (`/items/ID/stages`) and the TUI's Item view edit them stage by stage. What is
  missing is the editor: the graph that is seen and edited directly, as on the workflow page, for one
  todo, and a todo that starts without a canned workflow. Kind and workflow are create-only today.
* **Fix 1 (the parent).** The Move pop-over and the new-item page list every possible parent in one
  picker, the depth shown as up to 16 "— " in front of the title (`pages/item.rs` ~640-690).
* **Feature 1 (git repositories).** A resource is a link (`url`, `http` or `https` only) or a file
  (`file`); an address such as `git@host:group/repo.git` is refused today. What a repository
  resource holds and does is a question for the owner.

## The owner's answers to Q30 and Q31 (2026-12-25, verbatim)

> Q30: It's a git-cloneably URI (either HTTP(s), SSH, or GH CLI identifier + possibly a branch -- e.g. `#main`). Please clone it, and keep the reference in case folks want to refer to a different version, etc. So I care about vendoring + easily finding related repos (and resources).
>
> Q31: New schema is fine if there is a way to migrate an old one. I have started using noted, so migration is a prerequisite for using a new schema. Yet this is early days, so I don't want to be bogged down with schema hacking (that will carry forward technical debt)

The orchestrator's reading, to be confirmed by the owner:

* **Q30 is not the default.** A repository is cloned, not only referred to; the reference (address
  and branch) is kept beside the clone. The three spellings are HTTP(S), SSH and the GitHub CLI's
  `OWNER/REPO`, each with an optional `#BRANCH`. This is the "high" case of `DESIGN.md` §12 Q30:
  `noted` runs `git`, uses the network and meets credentials, so WP-157a, WP-157b, WP-158 and WP-159
  as planned are not built (`PLAN.md` M11 "Order") and repositories get a design round of their own.
* **Q31:** a schema 3 is allowed, under one condition: the owner's present stores are raised in
  place and lose nothing. No layer that keeps an older build syncing with a raised store is wanted.

## The owner's answers on how a repository is cloned (2026-12-25, verbatim)

The orchestrator asked: (1) where does the clone live, and does it sync: per device and not synced
(recommended), or vendored into the store and synced; (2) who runs `git`: the laptop only
(recommended), or also `noted serve`; (3) what "a different version" means: `noted` records the
commit it cloned and never moves it on its own, and `noted repo update` fetches and pins again on
request; (4) the installed `git` and `gh`, or a library.

> 1. Sure, let's only grab the contents of the repo on the device -- `sync` shouldn't even trigger an automatic `git pull`
> 2. Laptop only;
> 3. Yep! Make sense
> 4. Yep! Just use whichever git is on the `$PATH`

The orchestrator's reading: the clone is the device's own and never travels through `noted sync`;
sync never runs `git`; `noted serve` never runs `git`; the reference and the pinned commit are what
is stored and synced; `git` is the one found on `$PATH`, and no library is added. Not answered in
words: `gh` for the form `OWNER/REPO` (default: `gh` when it is on `$PATH`, else the GitHub HTTPS
address), and the reading of Q31 (a schema 3 that raises the present stores in place, and an older
build refuses a raised store).
