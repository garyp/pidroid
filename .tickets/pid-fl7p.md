---
id: pid-fl7p
status: open
deps: []
links: []
created: 2026-12-30T10:04:36Z
type: bug
priority: 4
tags: [ui]
---
# Keep the pie's "Other (N slices)" label inside its slice

Product manager follow-up to pid-c4ex (2026-12-30): the label ran past the edge of its slice on the emulator. PR 460 then split it over two lines; a widget test checks the text, but whether it now fits has not been checked on a device (ui/lib/charts/).

## Acceptance Criteria

On an emulator the label stays inside its slice, or sits beside it.

