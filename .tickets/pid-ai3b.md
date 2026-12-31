---
id: pid-ai3b
status: closed
deps: []
links: []
created: 2026-12-31T02:48:46Z
type: bug
priority: 3
tags: [tests, core, flaky]
---
# git_tool::a_pack_of_many_objects_leaves_the_heap_room sits at its 120 s limit on a cloud machine

In a 4-core cloud container (2026-12-31) it took 105 to 110 s with the machine idle, both with main's runtime-js and with the branch of pid-rgqp, and failed with 'submit did not finish within 120 s' (core/pidroid-core/tests/common/mod.rs) in pr-checks.sh and twice alone while another session's builds and tests ran (load 2 to 7). It clones with noCheckout.

## Acceptance Criteria

It passes on a loaded 4-core machine, or is with the scale tests that pr-checks.sh leaves to the full suite.


## Notes

**2026-12-31T05:31:21Z**

Duplicate of pid-gpnx, which holds this test; #490 gives it all CPUs under nextest. Closed without work here.
