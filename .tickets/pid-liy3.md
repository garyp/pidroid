---
id: pid-liy3
status: in_progress
deps: []
links: []
created: 2026-12-26T17:00:37Z
type: bug
priority: 3
parent: pid-2jly
tags: [core, ui, ux, conversation-and-approvals, release-2-4]
---
# Show runs Durable ends itself as failed in the run row

A run that Durable ends without the run task committing (task_faulted, or task_interrupted after repeated crashes) appends no pidroid.ext-run-end entry, so its row reads Done. These should be rare. The report handler in runtime-js/src/harness-adapter.ts is one place to mark them.

## Acceptance Criteria

A faulted or crash-looping run's row reads Failed.

