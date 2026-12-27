---
id: pid-lnpt
status: open
deps: []
links: []
created: 2026-12-27T04:26:46Z
type: task
priority: 3
parent: pid-tg2e
tags: [core, ui, ux, review]
---
# Follow-ups to the assistant's questions

Deferred from pid-qyw0 (design: docs/superpowers/specs/2026-12-27-agent-questions-design.md).

- An answer given after an app update, before the asking installed extension has loaded, is lost.
- Tests to add: an installed extension that declares an asker name; turning off or updating the extension while its question waits; ask_user called from codemode; parallel questions.
- Out of scope in the first version, to take up only if wanted: several choices at once, several questions in one card, timeouts.

## Acceptance Criteria

Each item is done or closed with a reason.

