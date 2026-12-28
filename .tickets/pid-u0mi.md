---
id: pid-u0mi
status: open
deps: []
links: []
created: 2026-12-24T23:42:27Z
type: bug
priority: 3
tags: [ui, core, ux]
---
# Keep composer text that is lost if the app is killed before it is stored

Follow-up of pid-lk8i (product review of PR 197, 2026-12-24). Not for 2.2.0. Two ways text is still lost when the app is killed:
- Text typed before the first conversation exists (a new install before its first send) is not stored.
- A send clears the stored draft at the tap, so text sent but not yet accepted is lost. The gap grows when Send opens the model picker or has to reopen a suspended runtime.

## Acceptance Criteria

After a kill in either window, the text is in the composer when the app reopens, and already accepted text does not come back.

## Notes

**2026-12-28T00:41:53Z**

2026-12-28: pid-97de keeps a sent message until it is stored (composer.pending.<conv>), which covers the send half of this. The window while the model picker is open still loses text.
