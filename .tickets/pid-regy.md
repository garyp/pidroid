---
id: pid-regy
status: open
deps: []
links: []
created: 2026-12-29T09:29:06Z
type: bug
priority: 3
tags: [tests, flaky]
---
# Flaky: git_tool::the_largest_pack_leaves_the_heap_room, the small clone can finish first under load

core/pidroid-core/tests/git_tool.rs (the_largest_pack_leaves_the_heap_room) expects the 'largest' clone to finish before 'demo' ("a second clone waits for the first"). The script starts both at once, so which takes the one large-job slot (runtime-js/src/builtins/git/pace.ts largeJob) depends on which gets there first. Failed once in the full workspace section on 2026-12-29 (the 2.5.0 release checks; output listed demo first, 3136 of 3137 tests passed), then passed 3 of 3 alone.

## Acceptance Criteria

The test does not depend on which clone takes the slot first, and still checks that the two are serialized

