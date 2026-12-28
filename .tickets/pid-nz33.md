---
id: pid-nz33
status: open
deps: []
links: [pid-pqqz]
created: 2026-12-28T22:06:44Z
type: bug
priority: 2
tags: [release-2-6, runtime-js]
---
# Refuse or handle one folder of nearly 10,000 files in git status

isomorphic-git's statusMatrix on a repository with 9,900 files in one folder ends the runtime with HeapExhausted (desktop, debug build, default heap, 2 s CPU slice, 2026-12-28); checkout of it works. 6,000 files in one folder work, with a peak of about 216 MiB. The 10,000-file limit (MAX_INDEX_FILES in runtime-js/src/builtins/git/iso.ts) was measured with 20 files to a folder. PiDroid's own statusMatrix (pid-pqqz) would end this. Until then checkTree in trees.ts could refuse a folder with more files than work.

## Acceptance Criteria

statusMatrix, checkout and pull on 9,999 files in one folder finish, or are refused with a plain message, without restarting the runtime.

