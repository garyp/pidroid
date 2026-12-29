---
id: pid-i2gg
status: open
deps: []
links: []
created: 2026-12-29T13:53:43Z
type: task
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, core, release-2-7]
---
# Replace fixed network deadlines with time without progress

Response headers must arrive within 60 s (which may include a push upload, inferred), media downloads have total deadlines of 30 s and 120 s, model retries give up after about 14 s and a stalled stream has no timeout. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

A slow transfer that is still moving is not cut; a stalled one ends with a plain error.

