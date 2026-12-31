---
id: pid-rflm
status: open
deps: []
links: []
created: 2026-12-29T13:53:43Z
type: task
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, release-2-8]
---
# Keep the full text of fetched pages and tool output readable

web_fetch cuts at 64 KiB of text with no way to read the rest; tool output and exports are cut or refused. Spill the full text to a file the model can page, as MCP and code-mode results already do. Related: pid-zjrq and pid-fe05 (git output). pid-9qbe (download to a workspace file) covers part of this. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

The model can read all of a fetched page, bounded by free storage.

