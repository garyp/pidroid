---
id: pid-wsio
status: in_progress
deps: []
links: []
created: 2026-12-25T00:34:19Z
type: bug
priority: 2
parent: pid-40lr
tags: [core, daily-reliability]
---
# Check that PiDroid starts on a really full disk

A failed bytecode cache write no longer fails the start (pid-prs1), but other writes on the start path still can. Found by reading the code, not reproduced: SurfaceStore::open and the harness boot's harness.db writes are fatal; BytecodeCache::open writes js/cache/version after a cache layout change. Also when the cache write fails, old entries are not evicted, so every start rebuilds even if they are what fills the space. With an edited-code overlay, two full-disk boot failures would count against the overlay and fall back to the original code.

## Acceptance Criteria

- With storage actually full, PiDroid either starts or says that storage is full, and does not set aside a good code overlay for it.


## Notes

**2026-12-25T00:35:27Z**

Product (2026-12-25): in 2.2.0 as P2; do it if ready in time, it does not hold the release. Keep it narrow and start by filling the storage on a run.cloud emulator to see what really fails. Required results: (1) PiDroid starts, or says plainly that storage is full and asks the user to free space; a raw database error is not enough, and not every startup write has to become optional. (2) A start that fails because storage is full never counts towards setting the user's own code changes aside; this matters most, because a set-aside version cannot be turned on again. From reading agent.rs, a SurfaceStore::open failure looks already uncounted (the count is taken back when 'counted' drops) unless that write fails too; the risk is failures after the runtime has the code, such as harness.db, which can also happen with the edited code already cached. Test both cases.
