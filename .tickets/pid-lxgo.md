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

ui/lib/conversation/ui_slots.dart:118: the conversation status row is a touch target plus frame padding (about 64-72 px) against the old one-line ChatStatsLine, on every conversation. Spec §5.4 allows 'close, not pixel-exact', but the owner should see it before merge. Also: the row is clipped without an ellipsis, and the stop-beside-send change shows when a run is live. Needs the owner's decision (keep, shrink, or compact variant). Source: Phase 8 final review, 2026-12-19 (docs/superpowers specs: extension UI surfaces, epic pid-3q46). (M9; deferred Task 6 minor)

