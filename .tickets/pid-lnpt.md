---
id: pid-lnpt
status: in_progress
deps: []
links: []
created: 2026-12-27T04:26:46Z
type: task
priority: 3
parent: pid-brni
tags: [core, ui, ux, review, release-2-5]
---
# Follow-ups to the assistant's questions

Deferred from pid-qyw0 (design: docs/superpowers/specs/2026-12-27-agent-questions-design.md).

- An answer given after an app update, before the asking installed extension has loaded, is lost.
- Tests to add: an installed extension that declares an asker name; turning off or updating the extension while its question waits; ask_user called from codemode; parallel questions.
- Out of scope in the first version, to take up only if wanted: several choices at once, several questions in one card, timeouts.

## Acceptance Criteria

Each item is done or closed with a reason.


## Notes

**2026-12-27T05:55:08Z**

From the product review of pid-qyw0, P3: the disabled Send looks like an enabled one, so nothing says why a tap does nothing; the bottom edge of Send is cut off by the question card's border.

**2026-12-27T15:18:01Z**

Product, 2026-12-27: moved to 2.5.0 when 2.4.0 was closed off. Not needed for the 2.4.0 release.
