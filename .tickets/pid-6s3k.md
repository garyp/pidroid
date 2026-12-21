---
id: pid-6s3k
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: chore
priority: 3
tags: [phase-8, review, tests]
---
# Test gaps in the extension-surfaces work

Two real gaps remain (checked at HEAD):

- `slot_set_host_fn_stores_entry` (`core/pidroid-core/tests/ui_slots.rs:437`) sets a slot through the `ui_slot_set` host function but does not check what is stored for the `order` and `conversationId` arguments. Assert both.
- No integration test covers the cross-task edges of an extension run (`core/pidroid-core/tests/ui_runs.rs` has the run tests): a run blocked on an approval card while the agent is idle, and Stop (`Agent::stop_turn`, `agent.rs:3138`) with only a run live and no turn.

Checked and not a gap: Rust refusing a write under `/app` is tested (`ui_slots.rs:296`, `update_under_app_is_refused`), and the catalog refusal test (`ui_slots.rs:650`) exercises the store.

## Acceptance Criteria

The three tests above exist and fail when the behaviour they cover is removed.
