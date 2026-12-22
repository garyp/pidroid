# PiDroid v2: phase numbering and roadmap decisions

Open work, and the order of the phases, are tickets: each phase is an epic in `.tickets/` that depends on the one
before it (`scripts/tk`, the `tickets` skill). This file says what each phase number means, how to read the older
numbers in earlier documents, and the owner's standing decisions about the roadmap.

## Phases

New work gets no phase number (owner, 2026-12-14): it is an unnumbered epic in `.tickets/`, since work now runs in
parallel. The numbered phases below keep their numbers.

Phases 0–2i, 4–6b and 7 are done. Phase 3 (on-device models, with the separate inference process) is deferred.

| Phase | What | Notes |
|-------|------|-------|
| 7 | Editing PiDroid's own JS on the phone | Done 2026-12-13. Design `../specs/2026-12-12-pidroid-v2-phase7-editable-js-design.md`; decisions and results `2026-12-12-phase7-decisions.md`. |
| 7b | Git in the app | One `git` tool passing calls through to isomorphic-git, callable from code mode, for any repo. Fast follow: native SHA-1 and compression. Independent of Phase 8; built first (owner, 2026-12-14). Design `../specs/2026-12-14-pidroid-v2-git-and-tickets-design.md`. |
| 7c | Tickets tools in the app | A generic tickets extension: `ticket_list`, `ticket_show`, `ticket_write` over wedow/ticket's format. Same design. |
| 8 | Extension surfaces and UI slots | Extension-owned surfaces in UI slots (status line, above and below the composer), the `onAction` tap path, custom input and dialogs, and commands. Design `../specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md`. |
| 8b | Renderers for custom entries, messages and tools | Split from Phase 8 (owner, 2026-12-17). |
| 9 | Upgrading npm packages on the phone | Pi Durable, pi-ai and the rest, with npm resolution on the phone; the owner leans to Deno's `deno_npm`. |
| 10 | The signed trusted side | The two-actor split, fingerprint-signed trusted JS, the independent review, permission logic moved out of Rust onto the kernel floor. Changes the security boundary: re-run Phase 4's adversarial review. |
| 11 | Conversation profiles | Named ceilings (verb and path prefixes) with standing grants, chosen per conversation; sub-agents only narrow them. |
| 12 | Conversation tree | The foundation for forks, sub-agents and scheduled runs. |
| 13 | Sub-agents | Designed together with agent roles, which overlap. |
| 14 | Per-message actions | Fork, copy, retry. Delete waits for upstream conversation deletion. |
| 15 | Scheduling tool | Builds on the lifecycle alarms (`Waker`). |
| 16 | UI design review | Make the app look nicer. Own brainstorm, with mockups. |
| 17 | A surface pane per conversation | Own brainstorm. |
| 18 | Binary files | `download` tool, binary-capable codemode (`fetch`, `fs`). |
| 19 | Projects | Own brainstorm. A surface pane per project follows as its own phase (reuses Phase 17). |

## Older phase numbers

The phases were renumbered three times. A document keeps the numbers of its date; read it through this table.

| Now (from 2026-12-12, third pass) | 2026-12-12, second pass | 2026-12-11 | 2026-12-07 |
|-----|-----|-----|-----|
| 7 Editing PiDroid's own JS | 7 (first half) | 7 | 11 |
| 8 Extension surfaces and UI slots | 8 | 14 | 12 |
| 9 Upgrading npm packages | 7 (first half) | 7 | 11 |
| 10 The signed trusted side | 9 | 7 | 11 |
| 11 Conversation profiles | 10 | 8 | 6c |
| 12 Conversation tree | 11 | 9 | 7-0 |
| 13 Sub-agents | 12 | 10 | 7 |
| 14 Per-message actions | 13 | 11 | 8 |
| 15 Scheduling tool | 14 | 12 | 9 |
| 16 UI design review | 15 | 13 | 10 |
| 17 A surface pane per conversation | 16 | 15 | 13 |
| 18 Binary files | 17 | 16 | 14 |
| 19 Projects | 18 | 17 | 15 |

The 2026-12-07 list also had Phase 5 (MCP OAuth) and Phase 6 (read-only calendar), both done under those numbers.

## Standing decisions

- **Order and grouping (owner, 2026-12-07):** the order is the owner's; grouping items into phases is the
  controller's call ("combine it into different phases as you see fit"). Each phase gets its own design, brainstormed
  where the table says so.
- **One design for conversation trees (owner, 2026-12-07):** the conversation tree, sub-agents, forking from a message
  and scheduled runs (Phases 12–15) are all variations of forking conversations, so they share one design, which
  starts from what Pi Durable provides: `../specs/2026-12-07-pidroid-v2-conversation-tree-design.md`.
- **No extension isolation (owner, 2026-12-12):** all untrusted JS, Pi Durable and every extension, shares one
  runtime, and per-extension permissions stay advisory (owner decisions 13 and 14,
  `2026-11-24-pidroid-v2-owner-decisions.md`). This supersedes "isolation of untrusted extensions" in the Phase 6
  design's "Later" list.
- **Interactive charts** (sliders that change the math behind a curve with no agent turn) are outside the phases:
  `../specs/2026-12-11-pidroid-v2-interactive-charts-design.md`.
- `post-v1-backlog.md`, the earlier list of smaller items, was retired on 2026-12-14; its open items are tickets, and
  git history has the file.
