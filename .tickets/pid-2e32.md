---
id: pid-2e32
status: open
deps: []
links: [pid-dsca]
created: 2026-12-26T17:37:00Z
type: bug
priority: 4
tags: [ui, ux, conversation-and-approvals]
---
# Refresh the text-only model notice when provider settings change

The composer's notice for an image on a model without image input reads the agent stats, which the UI feed pushes only when the conversation changes. After 'Accepts images' is toggled for the current custom model, or a fetched model list changes, the notice stays as it was until the conversation's next commit.

## Acceptance Criteria

The notice matches the model's image input after a provider change, without a new message.

