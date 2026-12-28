---
id: pid-lnpt
status: closed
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

**2026-12-28T01:24:00Z**

2026-12-28: done. An answer given before an installed extension has loaded is refused and the question stays. Tests added (an installed manifest cannot declare askerName, so that case tests the refusal; turn off and update; codemode; parallel). Disabled Send's label is greyed; the question card gets half the room and shows its scrollbar when it overflows. Not taken up, as out of the first version's scope with no request since: several choices at once, several questions in one card, timeouts.
