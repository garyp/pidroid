---
id: pid-ddfq
status: open
deps: []
links: [pid-ruzu]
created: 2026-12-29T13:53:43Z
type: task
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, core, design, release-2-7]
---
# Export and show large files without holding them whole

Markdown export refuses over 8 MiB and surface media over 64 MiB (16 MiB for images) because each is built or read whole in memory. The 32 MiB whole-file reads and writes are pid-ruzu, not this ticket. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

Export and media sizes are bounded by free storage.

