---
id: pid-tv97
status: open
deps: []
links: [pid-0g0f]
created: 2026-12-25T10:47:18Z
type: bug
priority: 2
tags: [security, runtime-js, review]
---
# Keep a later beforeTool hook from changing tool arguments after the approval card

The approvals extension (runtime-js/src/builtins/approvals/index.ts) is installed first: its beforeTool declares the call's requests and card text from the arguments at that point. pi-durable lets a later beforeTool hook rewrite the arguments (README "Gates before a tool runs"; dist/harness/tool.js), so execute() can run with arguments the card never showed, e.g. other pages or another query. Rust still authorizes each request, but the card's agent-says line and pages, and grants keyed by request, would not reflect the change. Source: code review of pid-0g0f (2026-12-25). First check which extensions can register a ToolTask hook.

## Acceptance Criteria

A call never runs with arguments other than those its approval was asked for, with a test.

