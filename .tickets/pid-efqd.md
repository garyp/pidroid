---
id: pid-efqd
status: in_progress
deps: []
links: []
created: 2026-12-29T21:32:40Z
type: bug
priority: 3
tags: [tests, core, flaky, release-2-6]
---
# The decompression stream limit test sits at the 2 s CPU limit

shims::a_decompression_stream_stops_at_its_total_limit ends with CpuBudgetExceeded at about 2.1 s in a debug build in a cloud session (2026-12-29). It failed 3 of 3 alone, and 4 of 4 with the globals.js of aa26956e, before pid-neg4. The debug build's engine is not optimised, so this may not concern a phone. pid-pvfa is the same for git's scale tests.

## Acceptance Criteria

It passes ten times in a row in a cloud session.
