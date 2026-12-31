---
id: pid-it8j
status: open
deps: []
links: [pid-7ej0]
created: 2026-12-29T15:39:21Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, release-2-8]
---
# Edit files over 32 MB in pieces

The edit tool refuses a file over 32 MiB: upstream's createEditTool holds the text whole several times (read, normalized, changed, encoded) and once in lines for the diff, and a heap that runs out restarts the runtime. The number was readTextFile's before 2.6.0 and was not measured for edit. Measure how large a file it changes in the 256 MiB heap, and find and replace through a FileHandle for larger ones.

## Acceptance Criteria

A 100 MB text file is edited without the runtime restarting, or the limit is measured and named in the limits audit.

