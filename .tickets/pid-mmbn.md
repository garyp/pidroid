---
id: pid-mmbn
status: open
deps: []
links: []
created: 2026-12-22T22:56:10Z
type: chore
priority: 3
tags: [core, review]
---
# Count engine InternalError poisonings against the extension, and let Stop interrupt the approval path lookup

From the PR #164 review. (1) A job's uncatchable engine error (core/runtime/src/runtime/quickjs.rs job_failed) poisons the runtime without a limit, so note_trip never turns off an extension that causes it repeatedly from a timer; consider counting it as an unattributed trip. (2) runtime-js/src/approvals.ts readToolPath uses BACKGROUND_CONTEXT and hostCall, so Stop does not interrupt up to ten lookups on a slow /shared provider; pass the hook's context and use hostCallUntil.

