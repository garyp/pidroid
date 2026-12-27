---
id: pid-8far
status: open
deps: [pid-3q46, pid-2jly]
links: []
created: 2026-12-12T00:00:00Z
type: epic
priority: 2
tags: [phase-9, release-2-5]
---
# Phase 9: Upgrading npm packages on the phone

Upgrade Pi Durable, pi-ai and the other npm packages from the phone, with npm resolution on the phone; the owner leans to Deno's `deno_npm`.

- Origin: the owner's app note (2026-11-30) "Update any JS without reinstalling the APK, including moving to a new Pi Durable version by prompting the agent and reloading the JS bundle". That note was first Phase 7's second half, then split off when the editable-JS phase was cut in two (owner, 2026-12-12, "third pass"): Phase 7 edits PiDroid's own JS (built); this phase upgrades the packages it depends on.
- Needs its own brainstorm and an upstream check of `deno_npm` and the alternatives. Phase 7's design (docs/superpowers/specs/2026-12-12-pidroid-v2-phase7-editable-js-design.md) and decisions (docs/superpowers/decisions/2026-12-12-phase7-decisions.md) are the base.

## Notes

**2026-12-27T01:50:30Z**

Owner (2026-12-27): planned for the release after 2.3.0 (epic pid-tg2e, tag release-2-4). Starts with its own brainstorm and design ticket, as the phase rules say.

**2026-12-27T02:38:15Z**

Owner (2026-12-27): moved to 2.5.0 (epic pid-brni); 2.4.0 holds work that needs no owner input upfront.
