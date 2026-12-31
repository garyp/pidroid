---
id: pid-gpnx
status: open
deps: []
links: []
created: 2026-12-31T02:36:59Z
type: chore
priority: 2
tags: [flaky, tests]
---
# Flaky: git_tool::a_pack_of_many_objects_leaves_the_heap_room passes the 120 s turn limit under load

core/pidroid-core/tests/git_tool.rs: its one turn clones 1,500,000 objects and failed with 'submit did not finish within 120 s' (tests/common/mod.rs) in the rust-affected job of scripts/pr-checks.sh on 2026-12-31 (pid-9wnb branch, shared machine, load about 7). It passed alone right after, in 121 s for the whole test, so it has little margin under that limit.


**2026-12-31T05:20:00Z**

Given all CPUs (threads-required in core/.config/nextest.toml), so nothing runs beside it. It takes about 106 s alone on a 4-core container, still close to the 120 s limit, so this stays open.

## Notes

**2026-12-31T05:31:21Z**

2026-12-31, PR 489 (from pid-ai3b): with main's runtime-js it took 105 s alone on an idle 4-core cloud container, and failed at 120 s in pr-checks.sh runs before #490.
