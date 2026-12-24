---
id: pid-ft48
status: open
deps: []
links: []
created: 2026-12-24T15:29:56Z
type: chore
priority: 3
tags: [runtime-js, tests, review]
---
# Keep answer-mode spend when the reply body has no usage, and test usage headers through the runtime fetch

From the PR 181 review. (1) runtime-js/src/builtins/tinfoil/websearch.ts records nothing when a 200 reply has no usage or is not valid JSON, though X-Tinfoil-Usage-Metrics gives the token counts and cost. (2) Nothing automated sends a custom request and response header through the runtime's fetch and Rust egress together, nor checks that answer mode's usage appears in harness usage().tools.

