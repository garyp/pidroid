---
id: pid-vjg8
status: closed
deps: []
links: []
created: 2026-12-29T01:45:46Z
type: bug
priority: 1
external-ref: gh-322
tags: [tests, tooling]
---
# Fix the shards.txt line that stops the sharded ui run

ui/integration_test/shards.txt has '240 edit_builtin set_aside_retry' (space, not comma) since #322 (f865dd42), so 'scripts/emulator-selftest.sh ui' without UI_ONLY, the release journey run (docs/release/checklist.md), exits at once with 'not "<seconds> <test>[,<test>...]"'. Fix: '240 edit_builtin,set_aside_retry' (with that change all 62 journeys passed on main addfad9d, 2026-12-29). Also consider a host-side check of shards.txt in scripts/pr-checks.sh, since nothing before an emulator run parses it.

## Acceptance Criteria

scripts/emulator-selftest.sh ui starts its shards; a PR check fails on a malformed shards.txt line


## Notes

**2026-12-29T01:46:36Z**

shards.txt line 67 is fixed (240 edit_builtin,set_aside_retry). The PR check that fails on a malformed shards.txt line is still to do, so the ticket stays open.

**2026-12-30T07:50:17Z**

scripts/emulator-selftest.sh --check-shards runs the sharded run's parser; the flutter-checks PR check and scripts/test.sh's ui section call it.
