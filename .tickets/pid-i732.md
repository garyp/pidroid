---
id: pid-i732
status: in_progress
deps: [pid-jlvo]
links: []
created: 2026-12-27T19:45:38Z
type: chore
priority: 2
parent: pid-brni
tags: [runtime-js, release-2-5]
---
# Small built-in clean-ups: past-conversations import and fs-search types

past-conversations should import pidroid:conversations; fs-search has type clean-ups. Source: Architect's survey: docs/superpowers/specs/2026-12-27-builtins-extensions-and-core-survey.md, section 5. Order (architect): the pid-jlvo design, then its build, then this.

## Acceptance Criteria

Both done or closed with a reason.


## Notes

**2026-12-28T10:34:21Z**

2026-12-28 (owner's question on the 2.4.0 changelog; architect): besides taking the types from pidroid:conversations, add a build check that nothing under runtime-js/src/builtins/ imports from outside its own folder except packages and pidroid:* modules, so this cannot come back. Product: P2 with that check.
