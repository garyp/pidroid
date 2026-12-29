---
name: tickets
description: >-
  PiDroid's ticket conventions and the `scripts/tk` CLI (wedow/ticket). Use when creating, updating, starting,
  closing or linking tickets; when planning a phase or turning plan tasks, follow-ups, deferred review findings,
  flaky tests or owner actions into tickets; and when choosing what to work on next.
---

# Tickets

`scripts/tk` runs wedow/ticket, pinned by commit; it fetches itself into `~/.cache` on first use. Tickets are
Markdown files in `.tickets/` (frontmatter plus a description), committed with the work they describe. IDs look like
`pid-ab12`, and any unique part of one works (`scripts/tk show ab12`). `scripts/tk help` lists every command.

## Commands

```bash
scripts/tk ready                       # open work whose dependencies are done
scripts/tk ready -T phase-8            # the same, one tag only
scripts/tk ls --status=in_progress     # work already started
scripts/tk blocked                     # open work waiting on a dependency
scripts/tk show <id>
scripts/tk create "<title>" -t <type> -p <0-4> --tags a,b --parent <epic> --external-ref gh-<n> \
  -d "<description>" --acceptance "<done when>"
scripts/tk start <id>
scripts/tk close <id>                  # and: reopen <id>
scripts/tk add-note <id> "<text>"
scripts/tk dep <id> <depends-on-id>    # and: undep, dep tree <id>, dep cycle
scripts/tk link <id> <id>              # related tickets, symmetric
scripts/tk query '<jq filter>'         # tickets as JSON
```

There is no command to change a title, priority, tags or description after creation: edit the ticket's Markdown file
directly (`tk edit` only prints its path outside a terminal). `tk closed` sorts by file time, which means nothing in
a fresh clone. Closed tickets stay in `.tickets/`; never delete one, because a dependency on a missing ticket never
resolves.

## What goes in a ticket

- **Search first:** before creating a ticket, search for one already filed (`scripts/tk query`, or `git grep -i
  '<words>' origin/main -- .tickets/` after a `git fetch` for tickets another branch filed), above all for a bug or a
  failing test. Reuse it, with a note, rather than filing a duplicate (owner, 2026-12-15).
- **All open work:** roadmap phases, plan tasks, follow-ups, deferred review findings, flaky tests and owner actions.
  Work found and not done now gets a ticket before the session ends, not only a note in a ledger, a scratch file or
  a chat message (`.superpowers/` is gitignored and deleted at phase end).
- **Self-contained:** the ticket body holds the item itself: what and why, the owner's words and decisions on it, and
  open questions. Don't keep work items in a separate list and point at it. Long design detail stays in specs, plans
  and decision docs, which a ticket names by file and section.
- **Created date:** when the item was first written down (in a spec, plan, decision doc, review or owner message) and
  that date is known, set `created:` to it rather than the day the ticket was made.
- **Never** secrets or personal information.

## Fields

- **Types:** `epic` is one roadmap phase or one unnumbered epic. The numbered phases, titled `Phase N: <name>`, are
  in `docs/superpowers/decisions/v2-list.md`. New epics get no number, since work now runs in parallel: title them by
  name only (owner, 2026-12-14). `feature` is a user-visible capability; `task` is engineering work,
  including design and planning; `bug` is wrong behaviour; `chore` is tests, tooling, docs and cleanup.
- **Priority:** 0 blocks current work or a release; 1 this phase; 2 the default, soon; 3 later; 4 someday.
- **Tags:** `phase-N` for work tied to a numbered phase; for an unnumbered epic, a short kebab-case tag chosen for it,
  named in the epic's description and carried by the epic and its children. Areas: `core`, `runtime-js`, `ui`, `android`, `a2ui`, `tests`,
  `tooling`, `docs`, `security`, `ux`. `review` is a deferred review finding; `flaky` is a flaky test; `upstream`
  waits on or reports to an upstream project. `owner` needs the owner's decision or action: don't close an `owner`
  ticket without the owner's answer. `design` marks design work. `owner-observations` marks the owner's observations and feature requests from using the app, and the work that grew out of one (a design's build tickets, a decision's follow-ups); the product manager gives these more weight when ranking (AGENTS.md, Tickets). Use these tags; add a new one to this list in the same commit when none fits.
- **Links:** `--external-ref gh-<n>` for a garyp/pidroid PR or issue. `scripts/tk link` connects related tickets,
  e.g. follow-ups a design should consider.
- **Writing one:** the title says what to do; the description says why, where (file paths) and the source (doc,
  review, commit); add `--acceptance` when "done" isn't obvious. Tickets have no assignee (`scripts/tk` drops tk's
  default).

## Phases and dependencies

- Each phase epic depends on the one before it (`scripts/tk dep`), so the order is the owner's. An unnumbered epic
  gets `dep`s only where the owner orders it against other work.
- Phase planning starts with one design ticket under the epic (`--parent`). When the plan is written, each plan task
  gets a child ticket of the epic, with `dep`s in the plan's order. The SDD ledger stays the per-plan execution log.
- At phase end, every deferred finding still open becomes a ticket: one per item, or one ticket listing small ones.
  Close the epic in the phase's last commit, before its PR merges, with a note naming the PR. The next phase's
  branch starts from there, so its epic is ready at once.
- `ready` does not look at `parent`: a ticket is held back only by its own `deps`. So every child of a phase that
  can't start yet needs a `dep` of its own, on the previous phase's epic; a parent alone holds nothing back.
- A follow-up to work that isn't merged yet depends on that phase's epic.
- Run `scripts/tk dep cycle` after adding deps.

## Status

- **Starting a ticket** (owner, 2026-12-23): mark it in progress in a commit of its own and push that commit to
  `main` at once, with no pull request and no force push. A temporary worktree keeps your work branch out of it:

  ```bash
  git fetch -q origin main
  git worktree add --detach <tmp-dir> origin/main
  cd <tmp-dir>
  scripts/tk start <id>    # a new ticket: `scripts/tk create …` first, in the same commit
  git add .tickets && git commit -m "Start <title> (<id>)"
  git push origin HEAD:main
  cd - && git worktree remove <tmp-dir>
  ```

  If the push is rejected because `main` moved, `git fetch origin main && git rebase origin/main` in the worktree,
  check that nobody else started the ticket, and push again. Then rebase your work branch onto `origin/main`.
- Before starting a ticket, check that neither `main` nor another branch has it in progress:
  `git fetch -q origin && git grep -l 'status: in_progress' $(git for-each-ref --format='%(refname)' refs/remotes/origin) -- .tickets/`.
- Every other status change lives on the work branch and reaches `main` when it merges.
- An `in_progress` ticket found at session start is either this session's work (resume it) or an open branch's
  (leave it alone). If neither, it was abandoned: set it back to `open` with a note saying so.
- Close a ticket in the commit that finishes it, and put its id in the commit message, e.g. `(pid-ab12)`.
- A ticket closed without the work done gets a note saying why first (`scripts/tk add-note`).

## Without `scripts/tk`

The PiDroid app has no `scripts/tk`; it has the tools `ticket_list`, `ticket_show` and `ticket_write`, which read and
write `.tickets/` in a folder of the file system (same format, ids and rules as above):

- Clone the repository with the `git` tool into a folder, e.g.
  `{op:"clone", dir:"/files/repos/pidroid", args:{url:"https://github.com/garyp/pidroid"}}`.
- `ticket_list {dir, view:"ready"}` lists what to work on (`blocked`, `closed` and `cycles` are the other views);
  `ticket_show {dir, id}` shows a ticket (`tree:"deps"` for its dependency tree).
- `ticket_write {dir, action, ...}` does what `scripts/tk` does: `create` (returns the id), `start`, `close`,
  `reopen`, `status`, `note`, `dep`, `undep`, `link`, `unlink`, and `set` for the fields `tk` has no command for.
- Then `branch`, `add`, `commit` and `push` the branch, and open a pull request with the `github` tool:
  `{op:"openPullRequest", repository:"garyp/pidroid", head:"<branch>", base:"main", title, body?}`.
  The tools only write files; closing a ticket in the commit that finishes it is up to you.
