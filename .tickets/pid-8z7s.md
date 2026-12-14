---
id: pid-8z7s
status: open
deps: []
links: [pid-dk3l]
created: 2026-12-03T00:00:00Z
type: feature
priority: 3
tags: [a2ui]
---
# A2UI: the agent calls phone-side functions

The agent calls functions that run on the phone (`RendererFunctionCalls`, a2ui.org guides/agent-integration.md). Example: the agent asks for the phone's locale or viewport.

- Needs a renderer-to-agent response path through Rust, and functions marked `allowedCallers: rendererOrAgent`.
- Source: the A2UI 0.3.0 / a2ui_core 0.10.0 upgrade survey (owner, 2026-12-03). Unplaced; the Phase 8 design ticket (pid-dk3l) decides whether it joins that phase. Check upstream first.
