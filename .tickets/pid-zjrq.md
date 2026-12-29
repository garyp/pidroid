---
id: pid-zjrq
status: open
deps: []
links: []
created: 2026-12-28T16:04:22Z
type: bug
priority: 2
tags: [runtime-js, limits]
---
# Let a git result be as long as the git tool says

The git tool says its result is cut at 256 KiB (runtime-js/src/builtins/git/index.ts, MAX_OUTPUT_BYTES and the description), but it sets no outputLimits, so Pi Durable cuts it at its defaults of 50 KB and 2,000 lines (pi-durable dist/harness/tool.js, outputLimits and afterHarnessResult). The assistant gets a fifth of what the description promises, and the tool's own note about the cut, which stands at the end, is lost. Found by reading the code on 2026-12-28. Either set outputLimits to match, as web-fetch does, or lower the tool's own cap and its description to 50 KB.

## Acceptance Criteria

A git result over 50 KB reaches the assistant up to the size the description names, with the tool's note about the cut.

