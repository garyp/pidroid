---
id: pid-bip3
status: open
deps: []
links: []
created: 2026-12-24T17:49:10Z
type: bug
priority: 2
parent: pid-40lr
tags: [ui, ux, daily-reliability]
---
# Arm a tall trusted card at either end of its scroll

A trusted card taller than the screen only arms its buttons when it fills the whole viewport (ui/lib/trusted/arming.dart, _fullyShown). Scrolled to the very bottom of the Inbox, the list padding under the card means it never does, so Install and Reject stay disabled until the user scrolls back up a little. Seen on a run.cloud Android emulator with a source card (2.2.0 work, 2026-12-24); the code predates it.

## Acceptance Criteria

A widget test: a card taller than the Inbox, scrolled to the end, arms.


## Notes

**2026-12-24T19:02:06Z**

Also affects the install card shown inline in a conversation (pid-cq8t): a tall card arrives with its buttons disabled until the user scrolls it slightly (seen on an emulator, 2026-12-24).
