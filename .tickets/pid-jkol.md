---
id: pid-jkol
status: in_progress
deps: []
links: []
created: 2026-12-31T01:23:05Z
type: bug
priority: 2
tags: [ui, core, ux, release-2-7]
---
# Say that storage is full when a message cannot be sent at 0 bytes free

Seen on an emulator (2026-12-31): with 0 bytes free, Send says only "Couldn't send that; try again.", which gives no hint that storage is the cause, and trying again cannot work. sendFailure (ui/lib/shell.dart) shows Rust's words only for some error codes. The fallback text is the same in 2.5.0.

## Acceptance Criteria

Send on a full disk says that storage is full.

