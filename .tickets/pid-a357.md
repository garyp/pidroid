---
id: pid-a357
status: open
deps: []
links: []
created: 2026-12-30T01:40:29Z
type: bug
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, runtime-js]
---
# Find why edit stalls when building a file of about 4 MB

Seen on the emulator during the grep work (pid-96gc): the edit tool stalled while a file was being built up to about 4 MB. Not reproduced otherwise, and no cause known. The edit tool is upstream's createEditTool (runtime-js/src/builtins/fs-tools/index.ts), which holds the text whole several times and diffs it by lines; that is a place to look, not a finding. Related: pid-it8j (edit on files over 32 MB, filed on the files-in-pieces branch).

## Acceptance Criteria

The stall is reproduced and fixed, or shown not to be in PiDroid.

