---
id: pid-h0te
status: closed
deps: []
links: []
created: 2026-12-26T14:40:49Z
type: chore
priority: 1
tags: [tests, docs]
---
# Run the affected device journey when a change alters what it looks for

Device journeys (ui/integration_test/app_test.dart) run only at release, so a PR that changes text or layout a journey expects is found then. It happened twice in 2.2.0: PR 191 changed when a tall card arms (web_search_asks_first failed on main, fixed in PR 215), and PR 210 changed the status row (model_picker_reaches_model failed on the release commit, fixed in PR 242 while the release waited). AGENTS.md already allows a heavier test when a change specifically needs it. Write down (docs/agent-memory/journey-subsets.md, or AGENTS.md if the owner prefers) that a change to user-visible text, widget structure or approval cards searches app_test.dart for what it changes and runs only the matching journeys with UI_ONLY before merge. Consider whether a host-side check can catch the common case without an emulator.

## Acceptance Criteria

The rule is recorded where implementers and reviewers read it, and names how to find the affected journeys.


## Notes

**2026-12-26T14:44:38Z**

Recorded in docs/agent-memory/journey-subsets.md. No host-side search check: the two 2.2.0 failures were a format behind a predicate and arming timing, which no string search finds. scripts/pr-checks.sh prints a reminder when ui/lib or runtime-js/src change.
