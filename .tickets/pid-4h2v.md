---
id: pid-4h2v
status: open
deps: []
links: []
created: 2026-12-31T15:57:05Z
type: chore
priority: 2
tags: [tooling, owner, release-2-7]
---
# Stop auto mode from holding up authorised merges

2.6.0 retrospective (pid-fjb4). Auto mode refused a merge the thread was authorised to make on PRs 398 (about 42 minutes, 12-29), 437 and 472 (12-30). 398 and 437 waited for messages from the owner; on 472 the coordinator passed on approvals already given and it merged about 40 seconds after the block was reported. Ask the owner whether to add a permission rule for the merge command.

## Acceptance Criteria

The owner has answered.

