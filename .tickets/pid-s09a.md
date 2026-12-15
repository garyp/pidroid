---
id: pid-s09a
status: closed
deps: []
links: []
created: 2026-12-11T14:27:10Z
type: chore
priority: 2
tags: [tests, android]
---
# Make the ui journeys' order dependencies explicit, then shard them

Hidden order dependencies among the ui journeys (docs/superpowers/plans/2026-12-11-pidroid-v2-phase6b-device-sources-calendar-rulings.md, item 5 under owner questions): make them explicit, then shard ui across emulators.


## Notes

**2026-12-15T09:13:47Z**

Already done in 01ef68b0 (2026-12-11): journeys seed their own state (ensureKey, ensureConversation, ensureInstructions, ensureLanProvider); four chains kept whole in ui/integration_test/shards.txt; emulator-selftest.sh ui shards over UI_SHARDS emulators (44/44 in 758 s vs 18m47s). Closed as stale; not re-run in this session.
