---
id: pid-zpas
status: open
deps: []
links: [pid-pqqz]
created: 2026-12-29T14:30:36Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, release-2-7]
---
# Check out a clone of more than 1,000,000 files

The checkout at the end of a clone keeps a table of its files in the heap: at most 1,000,000 files and 32 MiB of names, about 80 bytes a file. Use the walk of 2.6.0's checkout (switch.ts), which holds one path at a time. It is PiDroid's own limit, and stays in 2.6.0 (docs/superpowers/plans/2026-12-29-files-and-git-scale-with-storage.md, section 4).

## Acceptance Criteria

A clone of 2,000,000 small files is checked out, and one way of checking out is left.

