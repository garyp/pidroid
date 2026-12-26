---
id: pid-ftvn
status: open
deps: []
links: [pid-bdd1]
created: 2026-12-25T09:48:38Z
type: bug
priority: 3
tags: [ui, core, daily-reliability]
---
# Keep the inline approval card shown while a suspended agent reopens

Seen on a run.cloud emulator (2026-12-25, recording for pid-bdd1): returning to PiDroid with a pending approval card, the card disappears for a moment while the agent closed for waiting on the user reopens (core/pidroid-core/src/ui/app.rs ConvFeed::forward clears the live slots), then returns.


## Notes

**2026-12-26T14:49:46Z**

Moved out of the released 2.2.0 epic (pid-40lr) on 2026-12-26, unfinished; it has no parent until it is prioritised.
