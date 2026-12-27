---
id: pid-141c
status: open
deps: []
links: []
created: 2026-12-27T12:25:32Z
type: task
priority: 2
tags: [core, runtime-js]
---
# Record heap use and running work when the agent runtime hits a limit, and include it in bug reports

pid-jm8t could not be diagnosed: a bug report holds one conversation's data and no sign of what held the heap. When the runtime is replaced for a heap or CPU limit, keep the limit, heap bytes in use, the call that observed it and the kinds of tasks and tools running (no conversation text or arguments), and include these records in the bug report.

## Acceptance Criteria

A bug report made after a forced heap limit shows the record, with a test.

