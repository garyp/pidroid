---
id: pid-h08p
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: task
priority: 2
tags: [phase-8, review, owner, ux, security, release-2-5]
---
# Owner: mark sendUserMessage bubbles so they do not look typed by the user

`ctx.sendUserMessage` (documented at `runtime-js/agent-docs/docs/extension-ui.md:64`) adds a message to the conversation that renders like one the user typed. This is required by the spec and within the trust model, but showing where the message came from is a decision about trust and copy, so it is the owner's.

**Options for the owner:**
1. Leave it (the extension acts as the user; the run row already names the extension).
2. A small label on the bubble naming the extension (for example "via review"), always shown.
3. The label only for messages sent from a tap or command run, not for ones the user typed or approved.
Also pick the label text.

## Acceptance Criteria

The owner picks an option and wording; the chosen option is implemented in the message bubble (`ui/lib/conversation/`) with a widget test.
