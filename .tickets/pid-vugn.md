---
id: pid-vugn
status: closed
deps: []
links: [pid-dtdj]
created: 2026-12-30T09:35:59Z
type: bug
priority: 3
tags: [ui, ux, runtime-js]
---
# Show a git call's progress whole in a script's row

Seen by the product manager in the acceptance of PR #448, 2026-12-30: while a script runs a git checkout or switch, the row of the git call in the script's row cuts the progress words, so 'Finding files' reads 'F...'. The row's summary is '{args.op} {args.dir} {details.progress}' (runtime-js/src/builtins/git/package.json), and the folder takes the space before the progress (ui/lib/conversation/compact_row.dart, tool_row.dart, NestedCallRow).

## Acceptance Criteria

On a phone-wide screen the progress of a git call in a script's row reads whole, or the folder is cut before it.


## Notes

**2026-12-30T17:22:15Z**

Fixed: a view summary's {details.*} values that follow its {args.*} (git's progress) show whole and the args are cut first; where they don't fit beside the name they go under the line. Widget tests at 360 dp, text scale 1 and 2 (ui/test/codemode_view_test.dart).
