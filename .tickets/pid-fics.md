---
id: pid-fics
status: in_progress
deps: [pid-w3eh]
links: []
created: 2026-12-27T19:45:38Z
type: feature
priority: 2
parent: pid-brni
tags: [runtime-js, core, release-2-5]
---
# Add the official extension APIs the built-ins are missing (A1 to A5)

Tool path resolution (A1), a file-system object for libraries (A2), device request and result helpers (A3), time in the user's zone (A4) and image resizing (A5), as official pidroid modules so built-ins stop importing runtime internals. A1 and A2 first: git needs them. Source: Architect's survey: docs/superpowers/specs/2026-12-27-builtins-extensions-and-core-survey.md, section 2. Order (architect): the pid-jlvo design, then its build (pid-w3eh), then this.

## Acceptance Criteria

Each API is documented in the extension guide and used by the built-ins that needed internals for it.

