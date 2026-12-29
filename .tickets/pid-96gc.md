---
id: pid-96gc
status: in_progress
deps: []
links: []
created: 2026-12-29T13:53:42Z
type: bug
priority: 1
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js, core, release-2-6]
---
# Stop grep from missing matches in large files and long lines

grep skips files over 1 MiB without saying so (core/pidroid-core/src/vfs/grep.rs, MAX_GREP_FILE) and matches the regex against only the first 500 characters of each line, so it can report 'No matches found' falsely. Search files in pieces, match the whole line, cut only the output, and say what was skipped. See also pid-mmam (cut file listing). Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

A match past 1 MiB or past character 500 is found; anything not searched is named in the result.

