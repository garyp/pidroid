---
id: pid-rwg4
status: open
deps: []
links: []
created: 2026-12-27T11:01:15Z
type: chore
priority: 3
tags: [docs]
---
# Check the lightest design before adding hand-kept files or recurring chores

2.3.0 retrospective. The license notices fix (#247) added a per-package table and copied license texts that would need upkeep on every dependency change. After the owner asked about it, #262 replaced them with text generated from package metadata. Add to AGENTS.md or agent memory: a plan that adds data kept by hand, or a new step on every dependency update or release, names the lightest alternative and what it gives up, and the architect checks it before it is built.

## Acceptance Criteria

The rule is recorded where implementers and the architect read it.

