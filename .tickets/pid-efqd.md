---
id: pid-efqd
status: open
deps: []
links: []
created: 2026-12-29T21:32:40Z
type: bug
priority: 3
tags: [tests, core, flaky, release-2-6]
---
# Three core tests sit at the 2 s CPU limit and fail on a slower machine

shims::a_decompression_stream_stops_at_its_total_limit, git_tool::whole_tree_commands_on_the_most_files_they_take and git_tool::whole_tree_commands_on_the_widest_folder_they_take end with CpuBudgetExceeded in a debug build in a cloud session (2026-12-29), alone and in parallel. At aa26956e, before pid-neg4, the widest folder failed 1 of 1 and the most files 3 of 5; with pid-neg4 the most files failed 5 of 5, so a small slowdown from it is not ruled out. The decompression test failed 4 of 4 with aa26956e's globals.js. The debug build's engine is not optimised, so this may not concern a phone. pid-pqqz replaces the code of the two git tests.

## Acceptance Criteria

Each passes ten times in a row in a cloud session, or measures something other than the machine's speed.

