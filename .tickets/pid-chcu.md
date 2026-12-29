---
id: pid-chcu
status: open
deps: []
links: [pid-pqqz]
created: 2026-12-29T14:30:36Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, release-2-7]
---
# Push more than 500,000 objects at once

A push holds the ids of what it sends in the heap: about 200 bytes an object (measured 2026-12-29: 1,000,000 ids take 200 MiB), so 500,000 take about 100 MiB of the 256 MiB. Keep them in the columns that the clone's tables use (table.ts, task D1). A first push of a whole large history needs it. It is PiDroid's own limit, and stays in 2.6.0 (docs/superpowers/plans/2026-12-29-files-and-git-scale-with-storage.md, section 4).

## Acceptance Criteria

A push of 2,000,000 objects works within the heap, or stops only for time or the server.

