---
id: pid-mdii
status: open
deps: []
links: []
created: 2026-12-25T09:33:07Z
type: chore
priority: 3
tags: [ux, security, runtime-js]
---
# Make the force-push card say what it will do and what a lasting Deny covers

From the product check of the implementer's own choices in PR #184 (pid-yh90), 2026-12-25. Two points on the card shown before a force push or a remote branch or tag delete (runtime-js/src/builtins/git/index.ts and the approval card):
- For a remote delete the card's own line still reads POST <repo url>/force-push. Only the 'agent says' line says it is a delete, and that line is the agent's claim. The line PiDroid itself writes should say delete when it is a delete.
- Deny can be lasting, and a lasting Deny then refuses every changing request to the whole site, as on other cards. On this card that means later ordinary pushes to the same host are refused too. Check what the card tells the user about that scope, and make it clear if it is not.

## Acceptance Criteria

The card for a remote delete says in PiDroid's own words that a branch or tag will be deleted, and the lasting Deny choice says what it will refuse from then on. Shown on a run.cloud emulator.


## Notes

**2026-12-25T15:26:37Z**

First point closed by pid-ntj9 (product manager, 2026-12-25): the force push and remote delete card shows the tool's line, 'force push to, or delete, any branch or tag in this repository', on every such card, a delete included. The second point (what a lasting Deny refuses) is still open.
