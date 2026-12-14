# PiDroid v2: the v2 list

> Open work is tracked as tickets in `.tickets/` since 2026-12-13 (`scripts/tk`, conventions in the `tickets` skill, .agents/skills/tickets/SKILL.md); this
> file keeps the background.

The owner's prioritized work after Phase 4 (owner, 2026-12-07). It replaces the order in §12 "Later" of the
architecture spec and in `post-v1-backlog.md` for these items; those files keep the details of each item. The separate
inference process stays with Phase 3 (on-device models, deferred).

Each phase gets its own design (brainstorming where marked) and an upstream check before building.

| Phase | Items | Notes |
|-------|-------|-------|
| 5 | MCP OAuth | Reuses the 2h sign-in machinery (PKCE, loopback listener, token refresh in Rust egress). |
| 6 | Calendar, read-only | A device provider. Writes come later. |
| 7 | Subagents | Designed together with agent roles (post-v1 backlog), which overlap. Own brainstorm. |
| 8 | Per-message actions | Fork, copy, retry. Delete still waits for upstream conversation deletion. |
| 9 | Scheduling tool | Builds on the lifecycle alarms (`Waker`). |
| 10 | UI design review | Make the app look nicer. Own brainstorm, with mockups. |
| 11 | Changing the app without a new APK | Editable built-in extensions, JS updates, the two-actor architecture. Own brainstorm. Changes the security boundary: re-run Phase 4's adversarial review for it. |
| 12 | A2UI additions and extension UI slots | One phase: both need extension-owned surfaces and an `onAction` tap path. |
| 13 | A surface pane per conversation | Own brainstorm. |
| 14 | Binary files | `download` tool, binary-capable codemode (`fetch`, `fs`). |
| 15 | Projects | Then, as a follow-up phase, a surface pane per project (reuses Phase 13). Own brainstorm. |

Phases 7–9 share one design, made before Phase 7 (owner, 2026-12-07): subagents, forking from a message and
scheduled runs are all variations of forking conversations and keeping conversation trees. The design starts from
what Pi Durable provides for these (check the latest upstream first) and may add a shared foundation phase before 7.

Grouping was the controller's call (owner: "combine it into different phases as you see fit"). The order within the
list is the owner's.

## Changes after Phase 6b (owner, 2026-12-11)

- **Phase 6c: conversation profiles**, before Phase 7. Named ceilings (verb and path prefixes) with standing grants,
  chosen per conversation; sub-agents only narrow them. Source: the
  [Phase 6 design](../specs/2026-12-10-pidroid-v2-phase6-permissions-and-device-sources-design.md) "Later" (§12),
  which says "before Phase 7".
- **Not yet placed; decide after Phase 7, looking at the next work as a whole:**
  - **Extension isolation:** untrusted extensions in separate QuickJS contexts with Rust-mediated calls (Phase 6
    design §12 and "Later"). Overlaps Phase 11's two-actor architecture; consider folding it in. Note owner decision
    13 (`2026-11-24-pidroid-v2-owner-decisions.md`): per-extension isolation fights Pi Durable's architecture.
  - **Interactive charts:** sliders that change the math behind a curve with no agent turn. Proposal and open
    question in the [6b rulings](../plans/2026-12-11-pidroid-v2-phase6b-device-sources-calendar-rulings.md)
    ("Next after 6b", item 3).
- **Under discussion:** moving Phase 11 earlier, so more of the later phases can be built from inside the app.
- **Small items** are in `post-v1-backlog.md`, "Engineering backlog after Phase 6b".

## Renumbering (owner, 2026-12-11)

The owner moved "Changing the app without a new APK" ahead of the rest and asked for consecutive numbers. From
2026-12-11 the phases are numbered as below. Documents written earlier keep the old numbers; read them through this
table.

| New | Old | Phase |
|-----|-----|-------|
| 7 | 11 (+ extension isolation) | Changing the app without a new APK: editable built-in extensions, JS updates, the two-actor architecture, and extension isolation. Own brainstorm. Re-runs the old Phase 4 adversarial review. |
| 8 | 6c | Conversation profiles. |
| 9 | 7-0 | Conversation tree (the foundation for forks, sub-agents and scheduled runs). |
| 10 | 7 | Sub-agents. |
| 11 | 8 | Per-message actions. |
| 12 | 9 | Scheduling tool. |
| 13 | 10 | UI design review. |
| 14 | 12 | A2UI additions and extension UI slots. |
| 15 | 13 | A surface pane per conversation. |
| 16 | 14 | Binary files. |
| 17 | 15 | Projects. |

Unchanged: Phases 0–6b and Phase 3 (on-device models, deferred). Interactive charts stay unplaced.

## Extension isolation dropped (owner, 2026-12-12)

No per-extension isolation. Owner decision 13 (2026-11-24) stands: all untrusted JS, Pi Durable and every extension,
shares one runtime, and per-extension permissions stay advisory (decision 14). This supersedes "isolation of untrusted
extensions" in the Phase 6 design's "Later" list and the "+ extension isolation" in the renumbered Phase 7 row above.
Extension surfaces (old Phase 12, now 14) are proposed to move up to Phase 8, after the trusted/untrusted split.

## Renumbering, second pass (owner, 2026-12-12)

Phase 7 was split in two, with extension surfaces between the halves. This table replaces the 2026-12-11 one for
every phase after 6b.

| New | Phase | Was (2026-12-11 / original) |
|-----|-------|-----------------------------|
| 7 | Editable JS without an APK: edit built-ins, update any untrusted JS (Pi Durable included), local edits tracked against a base version across APK updates, PRs back to git | 7 (first half) / 11 |
| 8 | Extension surfaces and UI slots (A2UI additions, extension-owned surfaces, the `onAction` tap path) | 14 / 12 |
| 9 | The signed trusted side: the two-actor split, fingerprint-signed trusted JS, the independent review, permission logic moved out of Rust onto the kernel floor; re-runs the old Phase 4 adversarial review | 7 (second half) / 11 |
| 10 | Conversation profiles | 8 / 6c |
| 11 | Conversation tree | 9 / 7-0 |
| 12 | Sub-agents | 10 / 7 |
| 13 | Per-message actions | 11 / 8 |
| 14 | Scheduling tool | 12 / 9 |
| 15 | UI design review | 13 / 10 |
| 16 | A surface pane per conversation | 15 / 13 |
| 17 | Binary files | 16 / 14 |
| 18 | Projects | 17 / 15 |

Interactive charts are being built now as background work (design `../specs/2026-12-11-pidroid-v2-interactive-charts-design.md`).

## Third pass (owner, 2026-12-12)

The editable-JS phase was split: Phase 7 edits PiDroid's own JS; upgrading npm packages (Pi Durable, pi-ai and the
rest, with npm resolution on the phone; the owner leans to Deno's `deno_npm`) is its own phase. This replaces the
second-pass table from Phase 9 on.

| New | Phase |
|-----|-------|
| 7 | Editing PiDroid's own JS on the phone (design `../specs/2026-12-12-pidroid-v2-phase7-editable-js-design.md`) |
| 8 | Extension surfaces and UI slots |
| 9 | Upgrading npm packages on the phone |
| 10 | The signed trusted side |
| 11 | Conversation profiles |
| 12 | Conversation tree |
| 13 | Sub-agents |
| 14 | Per-message actions |
| 15 | Scheduling tool |
| 16 | UI design review |
| 17 | A surface pane per conversation |
| 18 | Binary files |
| 19 | Projects |

## Phase 7 done (2026-12-13)

Phase 7, editing PiDroid's own JS on the phone, is built. Its emulator journeys, boot gates (one missed by 10 ms,
accepted), full test run and final review passed; arm64 bytecode loading is checked on the owner's phone. Its decisions,
execution rulings and results are in `2026-12-12-phase7-decisions.md`. Phase 8 (extension surfaces and UI slots) is next.
