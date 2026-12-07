# PiDroid v2: the v2 list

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
