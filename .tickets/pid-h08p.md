---
id: pid-h08p
status: in_progress
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: task
priority: 2
tags: [phase-8, review, owner, ux, security, release-2-5]
---
# Mark sendUserMessage bubbles so they do not look typed by the user

`ctx.sendUserMessage` (documented at `runtime-js/agent-docs/docs/extension-ui.md:64`) adds a message to the conversation that renders like one the user typed. This is required by the spec and within the trust model, but showing where the message came from is a decision about trust and copy, so it is the owner's.

**Options for the owner:**
1. Leave it (the extension acts as the user; the run row already names the extension).
2. A small label on the bubble naming the extension (for example "via review"), always shown.
3. The label only for messages sent from a tap or command run, not for ones the user typed or approved.
Also pick the label text.

## Acceptance Criteria

The owner picks an option and wording; the chosen option is implemented in the message bubble (`ui/lib/conversation/`) with a widget test.

## Notes

**2026-12-27T19:53:39Z**

Since pid-xjep, a sendUserMessage entry carries data.origin='extension' and data.ext=<name>, stamped by the runtime (runs/conversation.ts). Use that marker, through the feed's origin field, rather than adding another; entries without it count as the user's.

**2026-12-27T20:09:38Z**

2026-12-27. Decision (coordinator, on the product manager's recommendation; the owner was told and can object): option 2, a small 'via (extension name)' label on the bubble, always shown. Build after pid-wqqs merges. Use the marker PR 317 adds to sendUserMessage entries (data.origin='extension', data.ext) to tell these messages apart; do not add a second marker. Acceptance: an emulator screenshot of a message an extension sent with its label beside one the user typed, and a widget test.
