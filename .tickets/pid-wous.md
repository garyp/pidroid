---
id: pid-wous
status: closed
deps: []
links: []
created: 2026-12-30T17:24:57Z
type: chore
priority: 2
tags: [tests, release-2-6]
---
# git_tool::merges_the_largest_text_it_takes can exceed the CPU budget beside other tests

In scripts/pr-checks.sh (rust-affected) on a 4-core cloud container (2026-12-30, branch of pid-awkn) it failed once with Runtime(CpuBudgetExceeded); alone it passed 3 of 3 in about 5 s. Same kind as pid-pvfa, whose tests are in SCALE_TESTS; this one is not.

## Acceptance Criteria

The test does not fail from load in PR checks.


## Notes

**2026-12-30T20:36:14Z**

2026-12-30, branch of pid-m0sq: git_tool::hostile_repositories_are_refused also fails with Runtime(CpuBudgetExceeded) (git_tool.rs:599) on a 4-core cloud container, in PR checks and alone, and the same with main's git/index.ts (2005db5c); other builds were loading the machine (load 3 to 9). merges_the_largest_text_it_takes failed alone too under that load and passed at load 3.

**2026-12-31T00:58:16Z**

pid-bqtr re-review (2026-12-31): the release run includes both tests, and #468 did not cover them. Proposed for 2.6.0: measure the longest CPU slice per hostile case and shorten it if near the 2 s default; do not just add them to SCALE_TESTS.

**2026-12-31T01:05:09Z**

2026-12-31, product manager: P2 for 2.6.0, because it can fail the release run.

**2026-12-31T03:11:02Z**

2026-12-31: cause 1 (hostile_repositories_are_refused, endless-lines): UploadPackAnswer.head (git/iso.ts) read every line of a piece of the answer without pausing, so one CPU slice took up to 1.85 s of the 2 s budget, idle. It now pauses (PacketReader); the slices are under 60 ms, and the test runs with the 500 ms slice. Cause 2 (merges_the_largest_text_it_takes): one synchronous isomorphic-git mergeFile call, about 0.32 s here (115 ms splitting lines, 200 ms diff3), in a slice of up to 0.37 s against the test's 0.5 s; against the 2 s default it is under a fifth, so the test has a 1 s slice and the product is unchanged.

Only our own read of the lines pauses. isomorphic-git parses the lines again without pausing, so an answer with a few MB of them still ends in CpuBudgetExceeded (pid-oqjh).
