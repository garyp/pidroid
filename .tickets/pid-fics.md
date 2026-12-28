---
id: pid-fics
status: closed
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


## Notes

**2026-12-28T22:39:16Z**

Done: pidroid:files (A1, A2), the pidroid:device request and result helpers (A3), pidroid:time (A4) and pidroid:images (A5), each documented in runtime-js/agent-docs/docs/extensions.md and used by the built-ins that needed internals for it. What calendar, device and tickets still import from approvals.ts is pid-omnu; fs-tools and fs-search standing alone is pid-2kg8; a removed device source is pid-6bon. For the 2.5.0 release notes: four new modules (pidroid:files, pidroid:device's helpers, pidroid:time, pidroid:images); extensions can read the phone's time zone without a permission; installed extensions can compute device requests.
