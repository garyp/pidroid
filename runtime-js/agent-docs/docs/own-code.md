# Editing PiDroid's own code

PiDroid's own JavaScript is TypeScript source under `runtime-js/src/` (core modules such as skills, schedule and
approvals in `src/core/`, built-in extensions such as the file tools in `src/builtins/`, the harness adapter and the
rest). You can change it from the phone. The user approves each change on a card, and PiDroid then runs the new code.
You can also push your commits to a branch and open a pull request.

Two things are not editable here: npm packages (Pi Durable, pi-ai and the rest) and the build configuration. Only
files under `runtime-js/src/` are.

## What a change comes with

Whoever reads your change takes what it says as checked, so before you propose it or open a pull request:

- **Run the examples**, exactly as written: an A2UI block with `render_ui`, under a surface id that this conversation
  has not used and that is not pinned (afterwards `deleteSurface` what it drew), JavaScript with `codemode`.
  `propose_source_change` builds the code under `runtime-js/src` without checking types, and builds no example in a
  comment or Markdown file. Do not run an example that changes or sends something. An example you cannot run (TypeScript,
  one with imports, or one no tool of yours runs) is not checked.
- **Make only claims you have checked.** State what the software does only if you ran it or read it in the code, and say
  which. Say what you have not checked.

A change you share as a pull request also needs these, which a change that stays on the phone does not:

1. **A ticket.** Tickets are files in `/files/repos/pidroid/.tickets/`; the conventions are in
   `.agents/skills/tickets/SKILL.md` there. Search them with `grep` first and reuse one that fits. Otherwise create one
   with `ticket_write` (`dir: "/files/repos/pidroid"`; `tool_search` loads it). The ticket goes in your branch. Never
   push to `main`: skip that file's steps that commit and push a ticket's start there.
2. **A test** that fails without the change, in a file `runtime-js/test/*.test.mjs` (CI runs no others). This covers
   text the model reads too: a test can check that a skill's examples compile. The phone has no Node.js, so you write
   it without running it: say so, and list it under Not checked.

The pull request's `body` says what changes and why, names the ticket, and has two lists: **Checked** (each thing run or
read in the code) and **Not checked** (everything else it relies on, including the tests and examples you did not run).

### Keep the source change in its own commit

After an update, PiDroid replays every commit up to the installed one, each whole. A ticket or test in one of them can
conflict, and then your change is left out. So commit only `runtime-js/src` and call `propose_source_change` on that.
For a pull request, the ticket and test go on the pull request's own branch, which starts at upstream `main` (see
"Send the changes to git"). Start the next change from the proposed commit, not from that branch.

## Change the code

1. PiDroid's source is a git repository at `/files/repos/pidroid`. The JavaScript is in `runtime-js/src` there, for
   example `runtime-js/src/builtins/fs-search/index.ts`. Edit the files with the file tools, add files by creating them
   and delete files with `git rm`. A built-in's `package.json` is editable, but its `name` must equal its directory.
2. Commit with the `git` tool, on any branch. The commit must be based on the version of PiDroid that is installed:
   after an update, rebase onto the newest `pidroid-base-*` tag. If the update carried installed changes over
   (`refs/pidroid/rebased/<12 hex digits>` of the new version exists) and your branch lacks them, start from that ref,
   or your change would drop them.
3. Call `propose_source_change` with a short description (at most 300 characters) and, if the commit is not `HEAD`,
   a `ref`: a branch, a tag or a 40-digit commit id. PiDroid takes the commit's `runtime-js/src`, builds it, and runs a
   smoke test in a sandbox: boot, one turn, one tool call, one A2UI render, the tool views and the built-in names. A
   change that does not build or fails the smoke test is refused with the error. Files outside `runtime-js/src` in the
   commit are not installed.

Later commits are not part of a proposal that was already made. Propose again after committing them.

While an approved change waits to be installed, you cannot propose another one.

## The card

The user sees a card with the commit, its message and the diff of each file against the code that runs now (edited, new
or deleted), the build and smoke results, and how many other changed files in the commit are not installed. It says
"Applies when the agent is idle". The user answers Install or Reject. The card has no fingerprint: this code is
untrusted, like an installed extension.

If your commit does not include a change of the user's that is installed, or one waiting to be checked after an update,
the card warns them that installing it removes that change. The tool's result says the same and names the change. Unless
the user wants it removed, put your change on top of it and propose again. A waiting change that you carried over may
still be warned about, when the update or your own change edits the same file: then tell the user what you carried over.

On Install, PiDroid keeps exactly the commit the card showed, whatever the repository says now. It waits until no turn is
running, then restarts the agent on the new code. A turn is never cut off by an install. The task Durable keeps
resumes after the restart.

## Versions and rollback

Each install is a new version. Settings → PiDroid's own code lists them, and one tap runs any of them, or the
original code alone. PiDroid also sets a version aside, with the reason, when it keeps PiDroid from starting: two
starts in a row that do not finish. A version set aside this way cannot be turned on again from Settings.

An edit to a built-in can add or change its tools, tool views, skills and the names an extension may import; these
take effect without a new app. An edit that changes the A2UI component catalog is refused, because the app draws
those components and needs an update for that.

## Send the changes to git

Your commits stay in the repository on the phone, and nothing needs a network or an account to install them. A pull
request is made from upstream's current `main`, not from the installed version's source. All `args` below are the `git`
tool's:

1. Always fetch `main` first, however new the installed version is: `fetch` with
   `{url, remote: "origin", ref: "main", remoteRef: "main", singleBranch: true, depth: 1, tags: false}` (about 12 MB;
   `url` is `origin`'s address).
2. `writeRef` with `{ref: "refs/remotes/origin/HEAD", value: "refs/remotes/origin/main", symbolic: true, force: true}`.
   Without it the push uploads the whole source tree.
3. `branch` with `{ref: <new branch>, object: "refs/remotes/origin/main"}`, `checkout` it, and `cherryPick` onto it,
   oldest first, only the commits your branch has after the `pidroid-base-*` tag it starts from. Then commit the ticket
   and test there.
4. A `cherryPick` that conflicts fails, names the files and changes nothing: tell the user which files clash, and
   push nothing until they have agreed a resolution. If the added or removed lines of the result differ from what is
   installed (`main` may already have part of the change), show the user before you push. If `main` already has all of
   it, say so and stop.
5. `push` the branch, then open a pull request. A push to a fork is rejected unless the fork's `main` is up to date:
   bring it up to date first (GitHub's `merge-upstream`, "Sync fork" on the site).

Open the pull request with the `github` tool: `op: "openPullRequest"` with `repository` (`owner/name`, from `origin`'s
address), `head` (the branch you pushed), `base` (`main`), `title` and `body`. To change an open pull request's title or
description, use `op: "updatePullRequest"` with `repository`, `number`, and `title` and/or `body`; if you don't know the
number, `op: "findPullRequest"` with `repository` and `head` gives it. Both tools use the user's GitHub token
(Settings → Secrets), and the user approves what they reach on cards.

Afterwards `checkout` your earlier branch.

## After a PiDroid update

If your branch had nothing of yours, PiDroid moves it to the new version at first start. Otherwise the folder stays as it
was, the Inbox says why, and your instructions say that the folder is behind: its files may be outdated. The new version
is already in the repository under the tag `pidroid-base-<12 hex digits of its commit>`, so catching up needs no network.

To only read the current code, leave the folder alone and read from the tag: with the `git` tool, `resolveRef` with
`{ref: "pidroid-base-..."}` gives its commit, `listFiles` with `{ref: "pidroid-base-..."}` lists its files, and
`readBlob` with `{oid: <that commit>, filepath}` reads one.

To bring the folder up to date, ask the user first unless they asked you to, and keep all of their work:

1. Commit changes that are not committed to a new branch (ask before you do).
2. Move untracked files that are in the way only with their consent. Never use `force`.
3. If the ref `refs/pidroid/rebased/<12 hex digits>` exists for the new version, PiDroid has already carried the
   installed commits over: create your branch at it, `checkout` it, and `cherryPick` onto it only the commits it lacks.
4. Otherwise create a branch at the tag (`branch` with `object` set to the tag), `checkout` it, and `cherryPick` each of
   the user's commits onto it, oldest first. Do not pass `checkout` to `branch`: that moves `HEAD` without the files.

`merge` and `pull` cannot do this: the versions share no history on the phone.

PiDroid also replays the commits that were installed onto the new version's code at first start. When they apply cleanly,
they are installed again without asking, and the working copy gets the result as `refs/pidroid/rebased/...`. When they
conflict, do not work with the new version or cannot be checked, the new code runs without them and the Inbox asks the
user to have you carry them over: bring the folder up to date as above and propose them again. The Inbox does not say why a change
does not work with the new version: proposing it again is refused with the error.

## Limits

- npm packages are not editable and not upgradable yet.
- An edit that changes the A2UI component catalog needs a new version of PiDroid.
- An import must come from the npm files PiDroid ships. An import outside them fails to build.
- One version of the changes is active at a time.
- Only `runtime-js/src` of a commit is installed.
- A version set aside by the boot watchdog cannot be turned on again from Settings. Its commits stay in the
  repository, where you can propose them again.
- Two times PiDroid is killed by Android in a row while it starts on new code count as two failed starts.
- Pushing needs the user's GitHub token, and a fork must be up to date with upstream `main`.
- If the check after an update cannot run on a phone, PiDroid stays on the original code. The commits are not lost.
- This code is untrusted, and the card has no fingerprint.
