---
id: pid-3kox
status: closed
deps: []
links: []
created: 2026-12-13T09:01:04Z
type: chore
priority: 2
tags: [tooling, tests]
---
# test.sh: resumable sections, no-fail-fast, disk headroom

From the Phase 7 phase-end runs:
- The workspace pass stops at the first failure even with NEXTEST_NO_FAIL_FAST=1 (nextest stops after the retry), hiding later failures; pass --no-fail-fast (or --max-fail) explicitly.
- A rerun after a fix repeats every earlier section; add a supported way to start from a named section.
- core/target/debug reaches about 22 GB and the disk fills; the stale-binary cleanup runs 'cargo nextest list', which rebuilds every test binary if they were deleted.
- In a cloud session Flutter and the Android SDK are off PATH and test.sh silently skips them (CLAUDE.md); consider failing loudly unless a skip flag is given.

