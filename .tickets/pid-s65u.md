---
id: pid-s65u
status: closed
deps: [pid-ba05]
links: []
created: 2026-12-15T02:10:40Z
type: chore
priority: 2
tags: [tests, flaky, core, release-2-5]
---
# Find why egress abort_before_headers_cancels hung once under full-suite load

In the Phase 7b phase-end run (2026-12-15) core/pidroid-core/tests/egress.rs abort_before_headers_cancels timed out at 300 s in the workspace test-hooks pass (nextest, full-suite load). It passed 5 of 5 reruns alone, each in about 0.14 s. A 300 s hang on a 0.14 s test looks like a lost wakeup or a missed abort in the fetch path rather than slowness. Branch claude/tickets-git changed core/runtime/src/shims/globals.js (streams) but not the egress abort path. Look for a race between the AbortController timer and the request start.

## Acceptance Criteria

Root cause found and fixed, or the test survives repeated runs under load (e.g. 20 full workspace passes)


## Notes

**2026-12-15T19:10:02Z**

2026-12-15: abort_before_headers_cancels passed in every iteration of the pid-90ni stress runs (about 130 iterations with 48 busy-loop processes, --stress-count at -j96, alongside fetch_abort_cancels_card_unless_closing). Not reproduced; that test's own race (pid-90ni) is fixed, which may have been the cause of reruns passing only on retry.

**2026-12-27T21:41:15Z**

2026-12-27 cause: the 100 ms abort could beat the connect, leaving the test server waiting in accept. The abort now waits for the server's accept. The 300 s hang reproduced by delaying the send 500 ms.
