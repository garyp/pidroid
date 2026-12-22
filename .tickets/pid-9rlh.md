---
id: pid-9rlh
status: open
deps: [pid-3q46]
links: [pid-ep0o, pid-pczk]
created: 2026-12-19T00:00:00Z
type: chore
priority: 3
tags: [phase-8, review, core]
---
# Slot store and attribution tidiness

Small items found in the final review of the extension-surfaces work (PR #148). Each one was checked in the code; do each or strike it with a reason.

- **Row cap per (slot, ext):** `SurfaceStore::slot_set` (`core/pidroid-core/src/ui_slots.rs:206-212`) counts `DISTINCT key`, so a key can hold a 32 KiB entry under any number of `conversationId` values, and the id need not name a conversation. Cap total rows (for example 8 keys x N scopes), or check the conversation exists.
- **Stale comment:** `core/pidroid-core/src/broker/mod.rs:243-246` says run routes are "in memory only"; pending routes are, but bound runs are rows in `policy.db` (`ui_runs.rs` module doc).
- **Unused parameter:** `ExtTools::set` takes `_version` (`core/pidroid-core/src/ext/loader.rs:487`) and ignores it. Drop it or use it.
- **Keep-only skipped after a runtime stop:** `load_extensions` (`agent.rs:4908`) returns false on `Loaded::Stopped` (:4958-4961) before `slots_keep_only` (:4981), so surfaces of extensions that are off or gone stay until the next clean boot (their taps fail with a snackbar). `Loaded::TimedOut` already turns the version off (which clears its slots), so only `Stopped` leaves surfaces. Related: pid-ep0o (a failed hot load) and pid-pczk (handlers after a failed hot load) are the hot-load side; this item is the boot-time side.
- **setSlot racing deactivate:** a live lease can set a slot after `cancel_task`; it is cleaned at the next boot. Reject the call or clean up on deactivate.
- **Duplicate name check:** `ui_runs::valid_ext_name` (`ui_runs.rs:783`) repeats `ext::manifest::is_name` (`ext/manifest.rs:224`, `[a-z0-9-]{1,64}`); reuse it.

## Acceptance Criteria

Each item is fixed (with a test where it changes behaviour) or struck in a note with the reason.
