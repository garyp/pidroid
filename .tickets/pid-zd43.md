---
id: pid-zd43
status: open
deps: []
links: []
created: 2026-12-28T15:49:24Z
type: chore
priority: 3
tags: [tests, flaky, core]
---
# Flaky: ui_runs::route_lost_with_the_process_says_the_run_did_not_run waited 120 s for its message

Seen once on 2026-12-28 on the branch of PR 351 (07aebe5b), with the backup, model_lists and ui_runs tests of core/pidroid-core/tests running together: "the run's message did not finish within 120 s" is the only wait of that length in it; the output was not kept. It then passed alone, 5 times under CPU load, and twice in the same set of tests. Not run on main for comparison. The quick PR tier does not include it. Not known: whether the first app sometimes runs the tapped run before its shutdown, so the second has nothing to refuse.

## Acceptance Criteria

The cause is known and the test, or the code, is fixed.

