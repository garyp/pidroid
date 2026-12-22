---
id: pid-lxgo
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: task
priority: 2
tags: [phase-8, review, owner, ui, ux]
---
# Owner: status row height and clipping after the slot status line

**Problem:** the conversation status row (`UiSlotRow`, `ui/lib/conversation/ui_slots.dart`, height logic about :118-130) is one touch target high plus the surface frame's padding (about 64-72 px), on every conversation. The one-line stats line it replaced was much shorter. The spec (section 5.4) allows "close, not pixel-exact", but the owner should see it before merge. Also: a taller segment is clipped without an ellipsis, and a Stop button now sits beside Send while an extension run is live.

**Options for the owner:**
1. Keep it as is (a clear touch target, more height).
2. Shrink: drop the frame padding for the built-in status line so the row is about one text line high.
3. Compact variant: keep the large row only when an extension fills a slot, and the compact one otherwise.
Also decide: ellipsis for clipped text (add it) and whether Stop beside Send stays.

## Acceptance Criteria

The owner picks an option; the chosen one is implemented and a screenshot or widget test shows the row height.
