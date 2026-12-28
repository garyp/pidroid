---
id: pid-1faf
status: in_progress
deps: []
links: [pid-wqqs]
created: 2026-12-27T22:20:18Z
type: task
priority: 3
tags: [ui, ux, review]
---
# Minor gaps in folded step runs (deferred review findings)

Deferred minor findings from the review of pid-wqqs (ui/lib/conversation/step_group*.dart and conversation_page.dart; design in docs/superpowers/plans/2026-12-27-fold-steps.md).

- A tool's question queued behind an extension run's dialog does not show "waiting for you": only the conversation's first dialog is reported (UiSlots.customInput).
- Keeping a run line in place after a toggle can fall short with tall rows, and it builds many rows in one frame on a 200-step run (_toggleSteps).
- The keep-open flag for landing thinking can miss when live pushes coalesce (_keepOpen).
- Expanded rows inside a long run collapse when scrolled far away.
- A question asked from inside a codemode script stays inside the script's folded row.


## Notes

**2026-12-27T22:35:45Z**

Also: with two parallel tool questions only the shown one reads 'Waiting for you'; a nested call of a nested call that asks leaves the listed child reading 'Sleeping'; the folded line says 'waiting for you' for a question only when the run is last in the feed.
