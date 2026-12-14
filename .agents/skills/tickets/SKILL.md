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
scripts/tk ls --status=in_progress     # work already started
scripts/tk blocked                     # open work waiting on a dependency
scripts/tk show <id>
scripts/tk create "<title>" -t <type> -p <0-4> --tags a,b --parent <epic> --external-ref gh-<n> \
  -d "<description>" --acceptance "<done when>"
scripts/tk start <id>
scripts/tk close <id>
scripts/tk add-note <id> "<text>"
scripts/tk dep <id> <depends-on-id>    # and: undep, dep tree <id>, dep cycle
scripts/tk link <id> <id>              # related tickets, symmetric
scripts/tk query '<jq filter>'         # tickets as JSON
```

## What goes in a ticket

- **All open work:** roadmap phases, plan tasks, follow-ups, deferred review findings, flaky tests and owner actions.
  Work found and not done now gets a ticket before the session ends, not only a note in a ledger, a scratch file or
  a chat message (`.superpowers/` is gitignored and deleted at phase end).
- **Not the detail:** specs, plans and decision docs keep it; a ticket names the file and section instead of
  copying it.
- **Never** secrets or personal information.

## Fields

- **Types:** `epic` is one roadmap phase, titled `Phase N: <name>` (the phases are in
  `docs/superpowers/decisions/v2-list.md`); `feature` is a user-visible capability; `task` is engineering work,
  including design and planning; `bug` is wrong behaviour; `chore` is tests, tooling, docs and cleanup.
- **Priority:** 0 blocks current work or a release; 1 this phase; 2 the default, soon; 3 later; 4 someday.
- **Tags:** `phase-N` for work tied to a phase. Areas: `core`, `runtime-js`, `ui`, `android`, `a2ui`, `tests`,
  `tooling`, `docs`, `security`, `ux`. `review` is a deferred review finding; `flaky` is a flaky test; `upstream`
  waits on or reports to an upstream project. `owner` needs the owner's decision or action: don't close an `owner`
  ticket without the owner's answer.
- **Links:** `--external-ref gh-<n>` for a garyp/pidroid PR or issue. `scripts/tk link` connects related tickets,
  e.g. follow-ups a design should consider.
- **Writing one:** the title says what to do; the description says why, where (file paths) and the source (doc,
  review, commit); add `--acceptance` when "done" isn't obvious. Tickets have no assignee (`scripts/tk` drops tk's
  default).

## Phases and dependencies

- Each phase epic depends on the one before it (`scripts/tk dep`), so the order is the owner's.
- Phase planning starts with one design ticket under the epic (`--parent`). When the plan is written, each plan task
  gets a child ticket of the epic, with `dep`s in the plan's order. The SDD ledger stays the per-plan execution log.
- At phase end, every deferred finding still open becomes a ticket: one per item, or one ticket listing small ones.
  When the phase's PR merges, close its epic with a note naming the PR.
- A follow-up to work that isn't merged yet depends on that phase's epic, and a phase-N child that can't start
  before the previous phase ends depends on that phase's epic.
- Run `scripts/tk dep cycle` after adding deps.

## Status

- `scripts/tk start <id>` when work begins.
- Close a ticket in the commit that finishes it, and put its id in the commit message, e.g. `(pid-ab12)`.
- A ticket closed without the work done gets a note saying why first (`scripts/tk add-note`).
