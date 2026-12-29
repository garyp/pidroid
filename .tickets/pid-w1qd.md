---
id: pid-w1qd
status: open
deps: []
links: [pid-pqqz]
created: 2026-12-29T14:30:36Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, release-2-7]
---
# Merge long or very repetitive texts

When both sides changed a text file, isomorphic-git's diff3 holds three versions and their comparison in the heap, and memory follows the lines that match in many places and not the bytes: three versions of 4,000 shuffled lines (31 KB each) ran a 256 MiB heap out of memory in Node, 64,000 lines with one edit on each side took 90 MB (2026-12-29). 2.6.0 measures a limit in QuickJS and makes a file past it a conflict that the user settles by picking a side. A linear-space comparison (Myers) with pauses would lift it. It is PiDroid's own limit, and stays in 2.6.0 (docs/superpowers/plans/2026-12-29-files-and-git-scale-with-storage.md, section 4).

## Acceptance Criteria

Merging the files of that measurement gives git's result within 128 MiB, and Stop works in it.

