---
id: pid-4dxw
status: closed
deps: []
links: []
created: 2026-12-26T17:07:51Z
type: feature
priority: 3
tags: [core, runtime-js, ux, release-2-4]
---
# Tell the assistant when its code change leaves out an earlier one

Follow-up to pid-xeuj and pid-d25a (2.3.0). When a proposed change to PiDroid's own code does not build on the user's installed change, or on one still waiting to be checked after an update, the approval card warns the user. The assistant is not told, so it cannot correct its proposal before the user sees the card. The implementer confirmed (2026-12-26) there is no security reason for that; it was left out for scope.

Wanted: the source proposal's tool result also tells the assistant that the proposal leaves out the earlier change and names it, so it can rebuild the proposal on top of it. The card's warning stays. Source: product review of the own-code changes, 2026-12-26.

## Acceptance Criteria

A proposal that leaves out the installed or waiting change returns a tool result that says so and names that change; the card warning is unchanged.


## Notes

**2026-12-27T03:11:10Z**

Done in PR #281; merge waits for the 2.3.0 release to be clear.
