---
id: pid-0pns
status: open
deps: []
links: []
created: 2026-12-29T13:53:43Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, core, design]
---
# Add a skill or extension from git without holding it in memory

Add from git stops at 32 MiB per repository, 16 MiB per object and 120 s because it receives in memory, unlike the clone in the git tool. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

The fixed caps are gone or re-based on free storage.

