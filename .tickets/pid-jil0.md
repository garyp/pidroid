---
id: pid-jil0
status: open
deps: []
links: []
created: 2026-12-30T12:01:55Z
type: feature
priority: 3
parent: pid-4lgq
tags: [runtime-js, ux, limits]
---
# Let a small clone run while a long one does

Only one clone, fetch or whole checkout runs at a time in all conversations (largeJob, runtime-js/src/builtins/git/pace.ts), because each may take up to 128 MiB of the runtime's 256 MiB heap. Since pid-859d the whole history of any repository can be cloned, which can take an hour or more for one like Linux. A clone in another conversation waits for all of that time, with 'Waiting for another git download to finish' on its row; Stop ends the wait. Everything else goes on. Idea: count each job's memory instead, since the measured peak of a receive is far below its budget, and let a small one start beside a large one. Source: pid-859d.

## Acceptance Criteria

A depth 1 clone of a small repository finishes while the whole history of a large one is still being received, and the runtime is not restarted.


## Notes

**2026-12-30T17:47:35Z**

2026-12-30, product manager's check: a clone or fetch that waits says 'Waiting for another git download to finish' on its row, and Stop ends it at once and leaves nothing (a_clone_that_waits_for_another_says_so_and_stop_ends_it). What is left here is running the small one beside the large one.
