---
id: pid-ultx
status: open
deps: []
links: []
created: 2026-12-30T23:13:04Z
type: bug
priority: 3
tags: [tests, core, flaky, release-2-8]
---
# env_conformance::a_file_that_does_not_fit_in_memory_is_an_error_and_not_a_restart fails now and then

On main (0e8dd7e2) on a 4-core cloud container, run alone, it failed in 2 of the few runs tried (cargo nextest --features test-hooks, --stress-count): env_conformance.rs:189, the first of two reads of /workspace/40 as text is refused ('EINVAL: /workspace/40 is 42 MB, more than fits in memory. Read it in parts.') after the earlier large reads of the test. Likely the memory of those reads is not freed yet when the next one asks; not looked into. If so, a real read can be refused the same way after other large reads.

## Acceptance Criteria

The test passes in 50 runs in a row, and a read that fits is not refused because of earlier reads that have ended.


## Notes

**2026-12-31T01:23:05Z**

2026-12-31, product manager: priority 3, for 2.7.0. The cause needs finding first: that the memory of the earlier reads is not freed yet is a guess nobody has checked.
