---
id: pid-prs1
status: in_progress
deps: [pid-xefg]
links: []
created: 2026-12-13T15:15:41Z
type: bug
priority: 2
parent: pid-40lr
external-ref: gh-113
tags: [phase-7, core, daily-reliability]
---
# A failed bytecode cache write should not fail the start

pipeline.rs: a failed BytecodeCache put fails the start, so a full disk shows a Retry screen instead of booting. Degrade to running the built code with a warning (final review, Task 8 row).

## Acceptance Criteria

- With no room to write the cache, PiDroid still starts on the code it just built, with a warning in the log and no Retry screen. It builds again at the next start.
- Failures that mean the code cannot run (reading the tree, a refused build, a damaged base) still stop the start as they do today.
- Tests: the existing disk_full_is_retryable test in pipeline.rs becomes one where a failed cache write still returns the built code, and a second load builds and caches it once there is room.
- Shown once on a run.cloud emulator, with the cache write made to fail or the storage filled.

## Notes

**2026-12-24T21:50:00Z**

Picked for 2.2.0 (product, 2026-12-24): a full phone should not lock the user out of the app. The write is in core/pidroid-core/src/jsbuild/pipeline.rs (the cache.put at the end of the load). Only the write changes; the Disk errors for reading stay. PR 189 adds three lines elsewhere in the same file. Check that nothing after the load needs the cached files on disk.
