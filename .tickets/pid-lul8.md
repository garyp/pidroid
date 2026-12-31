---
id: pid-lul8
status: open
deps: [pid-6bfk]
links: []
created: 2026-12-29T23:58:49Z
type: chore
priority: 3
parent: pid-sov5
tags: [phase-10, core, review]
---
# Fail loudly when the trusted bundle's bytecode does not load after an engine update

Architect's review of PR 432. The bytecode is compiled by the host's QuickJS and run by the phone's, which holds only while both come from the same pinned engine version: say so beside the comment in core/runtime/build.rs, and make a load failure loud in a dev build rather than a silent exit of the trusted process. An engine update is when it would break.

