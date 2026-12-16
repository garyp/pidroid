# Editing PiDroid's own code

PiDroid's own JavaScript is TypeScript source under `runtime-js/src/` (the file tools, the built-in extensions, the harness
adapter and the rest). You can change it from the phone. The user approves each change on a card, and PiDroid then
runs the new code. You can also send the user's approved changes back to git as a pull request.

Two things are not editable here: npm packages (Pi Durable, pi-ai and the rest) and the build configuration. Only
files under `runtime-js/src/` are.

## Change the code

1. PiDroid's source is a git repository at `/files/repos/pidroid`. The JavaScript is in `runtime-js/src` there, for
   example `runtime-js/src/builtins/fs-search/index.ts`. Edit the files with the file tools, add files by creating them
   and delete files with `git rm`. A built-in's `package.json` is editable, but its `name` must equal its directory.
2. Commit with the `git` tool, on any branch. The commit must be based on the version of PiDroid that is installed:
   after an update, rebase onto the newest `pidroid-base-*` tag.
3. Call `propose_source_change` with a short description (at most 300 characters) and, if the commit is not `HEAD`,
   a `ref`: a branch, a tag or a 40-digit commit id. PiDroid takes the commit's `runtime-js/src`, builds it, and runs a
   smoke test in a sandbox: boot, one turn, one tool call, one A2UI render, the tool views and the built-in names. A
   change that does not build or fails the smoke test is refused with the error. Files outside `runtime-js/src` in the
   commit are not installed.

Later commits are not part of a proposal that was already made. Propose again after committing them.

While an approved change waits to be installed, you cannot propose another one.

## The card

The user sees a card with each file's diff against the code that runs now, whether each file is edited, new or
deleted, the build and smoke results, and the base each file was edited from. It says
"Applies when the agent is idle". The user answers Install or Reject. The card has no fingerprint: this code is untrusted, like an installed
extension.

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

`open_pull_request` takes a title and an optional body. It makes a branch from the commit this PiDroid was built from,
with the installed version's files, and opens a pull request against `main` of `garyp/pidroid`. It returns the
address. The body lists the version, the commits and the smoke results.

It needs the user's GitHub token (Settings → Secrets): a fine-grained token for `garyp/pidroid` with Contents and
Pull requests, read and write. You never see the token. It is refused when no change is installed, when this PiDroid
was built from an unknown or uncommitted state, or when the build's commit is not on `main`. It makes several web
requests to `api.github.com`; the user approves them on cards while the call waits.

## After a PiDroid update

When PiDroid is updated, each edit is checked against the new code. An edit whose file did not change in the update
stays. An edit the update already contains is dropped. Any other edit is parked: the new code runs without it, and
the Inbox says so. If the kept edits together do not build or pass the smoke test, all of them are parked.

Parked files are readable in `/workspace/src-parked/<build commit>/`, one folder per update, with the same paths.
`PARKED.md` there says why, and a `<path>.deleted` file marks a deletion. To put an edit back, make the
change again on the current file in the repository using the parked copy, commit it and propose it as usual.

## Limits

- npm packages are not editable and not upgradable yet.
- An edit that changes the A2UI component catalog needs a new version of PiDroid.
- An import must come from the npm files PiDroid ships. An import outside them fails to build.
- One version of the changes is active at a time.
- A pull request needs a build from a clean commit that is on `main` of `garyp/pidroid`.
- A version parked by the boot watchdog or by an update cannot be turned on again from Settings. Its edits stay
  readable as parked files, which you can re-apply.
- Two times PiDroid is killed by Android in a row while it starts on new code count as two failed starts.
- Opening a pull request shows about six network cards, one for each GitHub path, unless the user allows the whole
  site.
- If the check after an update cannot run on a phone, PiDroid stays on the original code. The edits are not lost.
- This code is untrusted, and the card has no fingerprint.
