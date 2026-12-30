---
id: pid-eiwy
status: closed
deps: []
links: [pid-fixt]
created: 2026-12-29T21:29:01Z
type: bug
priority: 3
external-ref: gh-419
tags: [release-2-6, ui, ux]
---
# A review blocked by a PiDroid update says what happens next

Found in product acceptance of pid-fixt part 2 (2026-12-29). A waiting review that a PiDroid update blocked (its tests fail on this version of PiDroid) says why on its card, but not what the user can do or what happens next, and its notification reads as an ordinary waiting review. Add one plain line to the card: that it cannot be installed on this version, and that asking the assistant to bring it up to date makes a new review that replaces this one (or whatever is true; check the flow first).

## Acceptance Criteria

On an emulator the blocked review's card says why and what to do next.


## Notes

**2026-12-30T08:56:01Z**

A blocked review's card says first what to do (ui/review.rs) and its notification reads 'An extension can't be installed/updated'. Checked on a run.cloud emulator across an update.

**2026-12-30T09:31:45Z**

The blocked review's notification names the item ('<name> can't be installed/updated', 'Open PiDroid to see why.').
