---
id: pid-32am
status: open
deps: []
links: []
created: 2026-12-30T12:17:53Z
type: task
priority: 4
tags: [runtime-js, limits]
---
# Consider raising the 3,000-files-per-folder limit of isomorphic-git's commands

MAX_FOLDER_ENTRIES (runtime-js/src/builtins/git/iso.ts) was set when isomorphic-git walked a whole folder at once. Its walk is batched now: 4,000 files in one folder passed abortMerge and checkout with a 500 ms CPU slice (desktop, 2026-12-30: longest slice 184 ms, peak 111 MiB). Measure larger folders, with long paths, before changing the number. Applies only where line endings are rewritten.

