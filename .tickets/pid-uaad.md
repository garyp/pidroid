---
id: pid-uaad
status: open
deps: []
links: []
created: 2026-12-30T10:03:30Z
type: bug
priority: 2
parent: pid-4lgq
tags: [limits, runtime-js, security]
---
# Bound the Add from git folder walk against reused subtrees

With the folder and entry caps removed (PR 460), a hostile repository that reuses the same subtrees could make the 'Add from git' folder walk (runtime-js/src/skill-source.ts) grow exponentially; only the 120 s fetch timeout bounds it and the runtime may have no memory cap. Found in code review; not reproduced. Guard on the resource (visit each tree object once, or memory/time), not on a folder count (owner decision 40).

## Acceptance Criteria

A crafted repository with shared subtrees ends quickly with a plain result or message, without large memory use.

