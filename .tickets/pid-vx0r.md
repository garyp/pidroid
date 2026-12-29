---
id: pid-vx0r
status: in_progress
deps: []
links: []
created: 2026-12-29T13:18:09Z
type: bug
priority: 0
tags: [core, ui, security, owner-observations, release-2-6]
---
# Show every character of each diff line on review cards

Owner report 2026-12-29 (screenshot of an Inbox review card): diff lines end mid-word. Cause: diff_detail in core/pidroid-core/src/ext/proposal.rs keeps 300 characters of each line (MAX_DIFF_LINE_CHARS), since 2.0.0. The extension and skill cards count only dropped lines, so a cut line gives no warning at all; the own-code card counts cut lines in its install button. Product requirement: every character of every changed line is readable (wrap, never cut); anything left out is said in words with a count. Ships first, alone.

## Acceptance Criteria

A long changed line is fully readable on extension, skill and own-code review cards, in the Inbox and the conversation; lines left out by the size caps are counted on the card.


## Notes

**2026-12-29T13:46:06Z**

Owner, 2026-12-29: "It's fine to fold this into 2.6.0 instead of a separate 2.5.1 release." So this ships in 2.6.0, ranked first there; there is no 2.5.1.
