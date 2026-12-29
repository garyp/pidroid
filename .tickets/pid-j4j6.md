---
id: pid-j4j6
status: open
deps: []
links: [pid-xr3w, pid-5ncb]
created: 2026-11-28T00:00:00Z
type: feature
priority: 2
tags: [core, upstream]
---
# Delete conversation

Delete a conversation. Waits for upstream Pi Durable deletion (owner, 2026-11-28): earendil-works/pi#11026 and PR #12562 (`Harness.deleteConversations`).

- Adopt it when released, with secure delete on, and delete the conversation's attachments, pins and surfaces too.
- Deleting the open conversation switches to another one first (v1 `fix/bug-triage` 8ea77ff).
- Per-message delete (Phase 14) waits on the same upstream work. Context: plan 2a Task 0 (docs/superpowers/plans/2026-12-01-pidroid-v2-phase2a-rulings.md).
- Deleting a conversation also deletes its saved composer draft (its row in policy.db `composer_drafts`, core/pidroid-core/src/ui/drafts.rs) and the composer's in-memory draft (ui/lib/composer_drafts.dart), so nothing typed there stays on the phone or comes back; test both (product, 2026-12-25).

## Notes

**2026-12-27T11:51:18Z**

A conversation's own folder is /workspace/conversations/<date>-<conversation id> (runtime-js/src/conversation-folder.ts, pid-xr3w). Deleting the conversation removes it; when it holds files, the delete dialog says so. The id in the name tells the own folder from one shared with it: a fork works in its parent's folder, and deleting the fork must leave that alone.

**2026-12-28T01:12:55Z**

2026-12-28 (architect, PR 328): deleting a conversation must also remove the settings keys composer.pending.<id> and composer.held.<id> and the Durable document pidroid.composer-sends.
