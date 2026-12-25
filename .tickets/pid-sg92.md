---
id: pid-sg92
status: closed
deps: []
links: []
created: 2026-12-24T19:17:29Z
type: feature
priority: 1
parent: pid-40lr
tags: [ui, ux, daily-reliability]
---
# Repeat a tall install card's name and capabilities next to its buttons

A tall install card in chat lands scrolled to its end, so the extension's name and capabilities can be above the screen while Install is enabled (ui/lib/trusted/arming.dart arms a tall card at its end). On a tall card, show them again in short form next to the buttons. From the product review of PR 191; not needed for 2.2.0.

## Acceptance Criteria

On a tall install card, name and capabilities are visible together with enabled Reject/Install.


## Notes

**2026-12-24T21:23:46Z**

Product and architecture review: P1 for 2.2.0, PR 191 merges with it, and PR 190 merges only together with 191. Tall approval cards repeat Rust's request line too, and the end rule is opt-in per card. Source and skill cards show only in the Inbox, so their repeat can wait.
