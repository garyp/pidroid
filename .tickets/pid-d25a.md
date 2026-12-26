---
id: pid-d25a
status: in_progress
deps: [pid-40lr]
links: []
created: 2026-12-24T18:31:32Z
type: feature
priority: 2
parent: pid-2jly
tags: [core, ux, conversation-and-approvals]
---
# Keep waiting code edits in mind when a new change is proposed

Follow-up to pid-gykd (product review of PR 189). While an update check is waiting, a new change to PiDroid's own code is built without the waiting edits, and installing it ends the wait without telling the user (core/pidroid-core/src/jsbuild/install.rs, reconcile.rs check_waiting).

## Acceptance Criteria

The user is told before or when the waiting edits stop being checked, or the new change includes them.

