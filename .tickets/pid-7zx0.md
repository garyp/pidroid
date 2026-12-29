---
id: pid-7zx0
status: open
deps: []
links: []
created: 2026-12-29T13:53:43Z
type: task
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, core, design]
---
# Stage skills, packages and extension snapshots on disk

Snapshot, skill, package import and own-code caps (2 to 64 MiB, file and entry counts) exist because content is held and shown whole. Design with the software architect alongside pid-8far and the review card work; see architecture/limits-decision-and-2.6.0-check.md in project files. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

Sizes are bounded by free storage and reviews are paged.

