---
id: pid-js91
status: in_progress
deps: [pid-40lr]
links: [pid-qa66]
created: 2026-12-26T07:39:46Z
type: chore
priority: 2
parent: pid-2jly
tags: [ui, ux, conversation-and-approvals]
---
# Remove the repeated summary from tall approval and extension cards

Owner, 2026-12-26: 'I do agree that consistency is important. I'm not sure the repeat is needed for an approval card either. I'd remove it from there and drop qa66.'

Since 2.2.0 (PR #191), an approval or extension card taller than the screen repeats what is being approved in a box next to its buttons (ui/lib/trusted/arming.dart, summaryKey; picker cards also show 'Items selected: N' there). Source and skill cards never did (pid-qa66, dropped). Remove the repeat so every card behaves the same: the user has just read the card, and by the owner's trust principle (owner decision 36) a reminder is not missing information.

Keep the rest of the tall-card behaviour: the buttons still become active only once the end of the card has been shown. Decide in the plan whether 'Items selected: N' on picker cards stays, since it is a count the user cannot see elsewhere once scrolled; say which in the PR. Planned for 2.3.0.

## Acceptance Criteria

No approval, extension, source or skill card repeats its summary by the buttons; a tall card's buttons still arm only at its end (widget tests). Shown on a run.cloud emulator, with a release-note line.

