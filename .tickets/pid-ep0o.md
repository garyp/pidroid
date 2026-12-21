---
id: pid-ep0o
status: open
deps: [pid-3q46]
links: [pid-pczk, pid-9rlh]
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
tags: [phase-8, review, core]
---
# Clear a version's slot surfaces when its hot activation fails

**Problem:** a top-level `setSlot` in a module succeeds while the version loads (`load_version`). When `hot_load` then fails after `setSlot` ran, those surfaces stay. `hot_load` (`core/pidroid-core/src/agent.rs:5212`), arm `Loaded::Failed` (:5249): `blame` calls `record_failure` for a version that is not yet active, and `record_failure` (:5526) does not run `clear_slots` (`turn_off`, :5509, does, but only for an active version).

**Effect:** on a first install the failed extension's surfaces show (taps fail) until the next boot's keep-only drops them. On an upgrade the failed version's surfaces overwrite the still-active old version's under the same extension name.

**Covers what its neighbours do not:** this is about the slot store. pid-pczk is about the old version's command and `onAction` handlers after a failed hot load; pid-9rlh's keep-only item is the boot-time case. One fix to the failed-hot-load path may cover ep0o and pczk, so read both.

**Fix:** clear the name's slots on a failed hot load when the name was newly known, or have the old version set its surfaces again.

## Acceptance Criteria

A test: install a version whose module calls `setSlot` and then fails to load (first install, and upgrade over an active version). After the failed hot load, the store holds no surface of the failed version, and the old version's surfaces are still shown.
