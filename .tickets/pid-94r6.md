---
id: pid-94r6
status: open
deps: []
links: []
created: 2026-12-29T03:36:01Z
type: bug
priority: 3
parent: pid-brni
tags: [core, security]
---
# Keep a caller's extension names for a nested call gated after a restart

After a restart, a nested call whose gate runs before its caller's execute has run again misses the extensions behind the caller (runtime-js/src/asked-by.ts keeps the chain in memory and restores it as the caller's tool starts), so a question it asks may not name them. A narrow window: the app dies between a nested call's admission and its gate, or while the nested call is still parked at its gate. Source: review of pid-xa82 (2026-12-29).

