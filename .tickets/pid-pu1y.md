---
id: pid-pu1y
status: closed
deps: [pid-40lr]
links: []
created: 2026-12-15T12:56:19Z
type: feature
priority: 2
parent: pid-2jly
tags: [ui, ux, conversation-and-approvals]
---
# Tell the user when an attached image goes to a model that cannot see images

A photo attached in a conversation on a text-only model (e.g. ant-ling's Ling-3.0-flash) is replaced by pi-ai with a note (transform-messages.js downgradeUnsupportedImages); the user is not told. UiModel.images (core/pidroid-core/src/ui/api/types.rs) now says whether a model takes images, so the composer can warn on attach or send, or the picker can mark vision models. Found while fixing pid-1nm9.

## Acceptance Criteria

Attaching an image on a model without image input shows a notice before sending


**2026-12-26T17:35:00Z**

The composer shows a notice under the attachment chips while an image is staged and the conversation's model takes no images. Sending stays allowed. The feed reports the model's image input (`images` on the agent stats).
