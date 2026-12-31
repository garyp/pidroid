---
id: pid-4h2v
status: open
deps: []
links: []
created: 2026-12-31T15:57:05Z
type: chore
priority: 2
tags: [tooling, owner]
---
# Stop auto mode from holding up authorised merges

2.6.0 retrospective (pid-fjb4). Auto mode refused a merge the thread was authorised to make on PRs 398 (about 42 minutes, 12-29), 437 and 472 (12-30), each needing an owner message. Ask the owner whether to add a permission rule for the merge command.

## Acceptance Criteria

The owner has answered.

