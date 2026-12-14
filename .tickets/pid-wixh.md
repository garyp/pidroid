---
id: pid-wixh
status: open
deps: [pid-xefg]
links: []
created: 2026-12-13T15:15:41Z
type: bug
priority: 2
external-ref: gh-113
tags: [phase-7, core]
---
# Make GenerationStore's lock process-wide

GenerationStore::open/peek each build a new Mutex (generations.rs), so install/activate/park serialise only within one handle. Callers are serialised by env.lock, boot_lock or start order today, but the id choice and the open-time sweep are unsafe against a concurrent writer (e.g. a spawn_blocking write that outlives an aborted installer; the temp-file sweep at open can race a concurrent park's rename). Fix: a process-wide static like BASE_LOCK (final review M1; re-review minor).

