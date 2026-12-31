---
id: pid-r6vq
status: in_progress
deps: []
links: []
created: 2026-12-31T07:40:00Z
type: bug
priority: 2
tags: [runtime-js, review, release-2-7]
---
# Keep a long single-line result of a framed tool from being cut to nothing

Pi Durable cuts a tool's output back to the last newline, and the untrusted frame (runtime-js/src/approvals.ts UNTRUSTED_FRAME) ends in a blank line, so a framed tool whose result is one line over 50 KB reaches the model empty (web pages, MCP answers and script output can do this). The generic fix belongs in the frame or its cut, so that each tool does not grow its own trimming (software architect, 2026-12-31). When it lands, take out the model-call trimming in runtime-js/src/builtins/git (pid-fe05) and its row in the limits table (docs/superpowers/specs/2026-12-29-limits-from-the-environment.md). Planned for 2.7.0.

