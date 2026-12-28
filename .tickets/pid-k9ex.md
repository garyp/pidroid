---
id: pid-k9ex
status: closed
deps: []
links: [pid-dtdj]
created: 2026-12-27T16:18:57Z
type: bug
priority: 3
tags: [ui, ux, release-2-5]
---
# Give nested call rows the full width while their script waits for approval

Product follow-up to pid-dtdj (2026-12-27): while a script waits for approval, the script line's 'Waiting for you' column narrows the whole script box, so a nested row's summary gets only a few characters ('https://ht…' on an emulator; project files pid-dtdj/waiting.png). Nested rows should have the full width (ui/lib/conversation/tool_row.dart).

## Acceptance Criteria

A nested row under a waiting script is as wide as under a finished one.


## Notes

**2026-12-27T22:35:45Z**

Fixed in ui/lib/conversation/tool_row.dart: while a script's nested rows show, its status word sits under the box, not in a column beside it.
