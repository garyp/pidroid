---
id: pid-0j5d
status: open
deps: []
links: []
created: 2026-12-11T20:34:20Z
type: chore
priority: 3
tags: [review, ui]
---
# Code-mode A2UI renders: review minors

From ae597a7 and 8ce7c6e: Home pins can be partly applied while the feed shows every render, and only the first refusal reaches the agent; a crash between applying pins and writing the feed entry changes Home with no surface in the feed (add to docs/release/known-limits.md); the nested result no longer says how many Home copies were updated; the pin note is appended only when output is an array.


## Notes

**2026-12-26T08:47:45Z**

Owner, 2026-12-26: docs/release/known-limits.md now lists only major or surprising limits. The request to record the pin/feed crash window there is moot; do not add it. This also covers the script-drawn screen limits cut from that page (lost screen, partial pins).
