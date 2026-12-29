---
id: pid-qtn6
status: open
deps: []
links: []
created: 2026-12-29T14:31:03Z
type: feature
priority: 3
tags: [ui, limits]
---
# Tell the user when an attached image is not sent to the model

An image past a request's budget (runtime-js/src/core/attachments/index.ts SUBMISSION_IMAGE_BYTES, image-budget.ts) or over the largest image PiDroid prepares stays attached, and the model gets a note or placeholder naming its path instead of the picture. The composer and chat say nothing to the user. With no cap on attachments per message (pid-7l5s) a message can hold many more images than one request takes. Plan: docs/superpowers/plans/2026-12-29-pid-7l5s.md, 'Choices made here'.

## Acceptance Criteria

The user can see which attached images the model was not sent.

