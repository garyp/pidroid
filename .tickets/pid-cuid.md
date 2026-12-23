---
id: pid-cuid
status: closed
deps: []
links: [pid-ujws, pid-bund, pid-csvd]
created: 2026-12-19T16:19:35Z
type: bug
priority: 3
tags: [tests, core, flaky]
---
# Flaky under full-suite load: bundle memory-cap kill and dismissed-notice shutdown

In a full scripts/test.sh run on 2026-12-19 (76 min, loaded cloud box), two tests failed and then passed when run alone: bundle_op bundle_killed_by_memory_cap_is_killed_not_refused got Err(Unavailable("timed out")) instead of Err(Killed) (a different symptom from the closed pid-ujws thread-pool cause), and ext_blocked dismissed_notice_stays_dismissed failed at tests/ext_blocked.rs:259 with Agent(CloseTimeout("calls in flight did not finish")) on shutdown. Likely fixed time budgets under CPU contention; see docs/agent-memory/test-timing.md.

## Acceptance Criteria

Both pass in three consecutive full scripts/test.sh runs, or their time budgets scale with load as test-timing.md describes.


## Notes

**2026-12-21T23:24:33Z**

pid-bund (closed as a duplicate of this ticket) tracked the same bundle_op timeout: it timed out several times during the extension-surfaces work (PR #148) in loaded workspace passes, most recently 2026-12-21 (38 s), and passed each time when rerun alone. Fix idea from it: find what the test waits on (a clock or a fixed timeout) and wait for the event instead, or give the test a CPU-budget test group (docs/agent-memory/test-timing.md).

**2026-12-23T16:22:40Z**

2026-12-23: failed again in full.yml run 51366959504 (part 2 of 4, branch of PR #168) with a third symptom: Err(Refused("cannot start the build runtime: Resource temporarily unavailable (os error 11)")) at tests/bundle_op.rs:99. The tiny tree had just built under the same 512 MiB cap, so the runtime's thread spawn under RLIMIT_AS is near the edge and varies run to run (address-space layout), not only a timing issue.

**2026-12-23T19:31:39Z**

2026-12-23: root cause of the bundle test's failures found and fixed. The Tokio runtime each build started could not create its threads once the threads already running had reserved malloc arenas (up to 64 MiB each) out of the 512 MiB cap, and that failure was reported as a refusal; reading the tar could also run out (a fallible read) and refuse. The converter now builds one runtime before the tree is read and aborts if it cannot (a kill), every build reuses it, and running out of memory while reading the tar aborts too. Reproduced locally with the real tree under 256 MiB: refused before, killed after. The dismissed-notice failure is a separate issue, did not reproduce in 24 loaded runs, and moves to pid-csvd.
