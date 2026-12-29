---
id: pid-43wq
status: in_progress
deps: []
links: []
created: 2026-12-29T14:58:01Z
type: task
priority: 2
external-ref: gh-386
tags: [a2ui, docs, owner-observations]
---
# Tell the assistant how render_ui surface updates patch by id (PR 386)

PR 386, written by the on-device assistant, rewrites the surface-update paragraph of the render_ui skill (runtime-js/src/core/a2ui/skill-body.md): an update is a patch keyed by component id, so a changing surface should use a fixed template tree and data-only updates. The owner asked for it to be reviewed, updated and merged.

## Acceptance Criteria

Every statement in the new text matches how the code behaves, PR checks pass, and it is merged after the 2.5.0 release tests.

