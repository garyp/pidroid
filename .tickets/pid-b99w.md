---
id: pid-b99w
status: closed
deps: [pid-40lr]
links: []
created: 2026-12-19T16:36:24Z
type: bug
priority: 2
parent: pid-2jly
tags: [runtime-js, tooling, core, owner-observations, conversation-and-approvals]
---
# A shallow clone of this repository cannot complete on the device

Owner report (2026-12-18): "It seems like either the limits are too strict or maybe the performance of git within quick-js is too slow, but we should be able to do a shallow clone of this repository on the device without problems, so we need to fix it one way or another."

Observed on 2026-12-19 while working in this repository: fetching `main` with `depth: 1, singleBranch` was cut off after about 41 s, and again under a 10-minute deadline; a fresh clone with `depth: 1, noCheckout` was cut off after about 71 s; the original full fetch died with "EIO: out of memory". The interrupted fetches leave a `shallow` boundary entry and an unindexed pack, so the repository is left claiming a commit it does not have; indexing the partial pack ran 13 minutes without producing an index.

Wanted: a shallow clone or fetch of this repository completes on the device in a practical time and memory budget, and an interrupted attempt leaves the repository usable and retryable (no bogus shallow boundary, no unindexed pack).

Pointers: the git tool runs isomorphic-git inside the runtime's QuickJS (runtime-js/src/builtins/git/index.ts, fs.ts); the transfer is one pack download with no resume. The exact cause (tool deadline, QuickJS throughput, memory, pack size) is for the implementer to establish; fix it one way or another as the owner says.

Acceptance: from the phone, a fresh shallow clone of garyp/pidroid completes and supports log, checkout and commit; memory stays within the app's budget; an interrupted fetch can be retried without repairing the repository by hand.

## Notes

**2026-12-26T16:46:44Z**

Cause: indexing a fetched pack is pure JS with no I/O, so it outlasted the runtime's 2 s CPU slice, which restarts the runtime. The git tool now pauses between isomorphic-git's indexing steps; a failed fetch/pull/fastForward is undone. Verified on a run.cloud emulator against the mock GitHub (a copy of this repository): clone, log, branch, commit. Larger histories: pid-zupe.
