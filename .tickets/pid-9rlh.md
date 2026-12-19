---
id: pid-9rlh
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: chore
priority: 3
tags: [phase-8, review, core]
---
# Phase 8 slot store and attribution tidiness

Small items, each confirmed at HEAD:
- Cap rows per (slot, ext), not only distinct keys: core/pidroid-core/src/ui_slots.rs:206 counts DISTINCT key, so one key may hold a 32 KiB entry under any number of conversationId values, which need not name a conversation (M4). Cap e.g. 8 keys x N scopes, or check the conversation exists.
- core/pidroid-core/src/broker/mod.rs:245 says run routes are 'in memory only'; bound runs are policy.db rows (M5).
- ExtTools::set takes an unused _version (core/pidroid-core/src/ext/loader.rs:487); drop it or use it.
- Keep-only is skipped on early returns: load_extensions in core/pidroid-core/src/agent.rs returns false on Loaded::Stopped and TimedOut before slots_keep_only (around line 4960-4982), so surfaces of extensions that are off or gone stay until the next clean boot (taps fail with a snackbar). The I3 fix did not cover this.
- setSlot racing deactivate: a live lease can set a slot after cancel_task; cleaned at the next boot. Reject or clean on deactivate.
- ui_runs::valid_ext_name (core/pidroid-core/src/ui_runs.rs:783) duplicates ext::manifest::is_name; reuse it.
Source: Phase 8 final review, 2026-12-19 (deferred minors triage, epic pid-3q46).

