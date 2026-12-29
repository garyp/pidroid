---
id: pid-ddfq
status: open
deps: []
links: []
created: 2026-12-29T13:53:43Z
type: task
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, core, design]
---
# Read and write files in pieces instead of whole

Whole-file reads and writes stop at 32 MiB (MAX_CALL_BYTES: envFs, edit, image read, /shared reads and writes, one write call), Markdown export at 8 MiB, media at 64 MiB, because each holds the whole. Needs a design with the software architect. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

A file larger than 32 MiB can be read, written and edited, bounded by free storage.

