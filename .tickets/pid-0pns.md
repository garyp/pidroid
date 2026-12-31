---
id: pid-0pns
status: open
deps: []
links: []
created: 2026-12-29T13:53:43Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, core, design, release-2-8]
---
# Add a skill from git without holding it in memory

Add from git stops at 32 MiB per repository, 16 MiB per object because it receives in memory, unlike the clone in the git tool, and at a fixed 120 s. pid-uvgv (extensions from git) would reuse this fetch. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

The fixed caps are gone or re-based on free storage.

