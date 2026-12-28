---
id: pid-fe05
status: open
deps: []
links: []
created: 2026-12-28T15:40:26Z
type: bug
priority: 2
tags: [runtime-js, review]
---
# git tool output is cut at Pi Durable's 50 KB default, below its own 256 KiB cap

runtime-js/src/builtins/git/index.ts sets no outputLimits, so Durable's default cuts before the tool's own cap. Found by reading during pid-hep8; not reproduced.

