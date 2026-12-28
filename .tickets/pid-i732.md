---
id: pid-i732
status: closed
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

**2026-12-28T21:13:05Z**

Done: past-conversations takes its types from pidroid:conversations, fs-search its grep types from pidroid:files (type-only exports: ListedConversation, Said; GrepFileOptions, GrepFileLine, GrepFileResult). fs-tools already imports nothing from outside its folder. build.mjs fails on any import from outside a built-in's folder, types included, apart from OUTSIDE_IMPORTS in runtime-js/build-plugin.mjs (calendar, device, tickets), which only shrinks.
