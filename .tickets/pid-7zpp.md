---
id: pid-7zpp
status: closed
deps: [pid-40lr]
links: [pid-lh4b, pid-0okq, pid-wqqs]
created: 2026-12-18T14:54:02Z
type: feature
priority: 2
parent: pid-2jly
tags: [ui, ux, owner-observations, conversation-and-approvals]
---
# Make tool calls and thinking compact in the conversation

Owner observation (2026-12-18): "The tool calls and to a lesser extent thinking blocks currently take up a lot of space in the conversation UI. Let's come up with a more compact visual representation that still allows expanding and seeing all the details if I want to. In the normal course, I want the focus of the conversation UI to be on my prompts, the agent's responses, and any UI surfaces, not the intermediate things like tool calls."

Today each tool call is its own outlined card with a header and padding (ui/lib/conversation/tool_row.dart), so a turn with several calls reads as a stack of boxes; thinking is a header row above the answer (ui/lib/conversation/thinking_row.dart).

Wanted: a compact default for tool calls and thinking, with all details one tap away. Running, failed and waiting-for-you calls must stay visible without expanding, and a pending approval card must stay prominent. Tool views (Gateway.toolViews) still render in the row. Consider an expand-all affordance for copying or debugging.

Related: pid-lh4b (tool views seeing the row's expanded state). The Markdown export already folds thinking and tool output into details (spec 2026-12-05 phase 2f, L511), a useful precedent.

Acceptance: a normal multi-tool turn shows the prompts, replies and surfaces with tool calls as compact rows rather than one card each; tapping a row shows all arguments, output and details as today; running, failed and waiting states remain visible without expanding.


## Notes

**2026-12-26T15:03:18Z**

Done: each tool call and thinking block is one slim line (ui/lib/conversation/compact_row.dart, tool_row.dart, thinking_row.dart). Own choices, accepted by product review: 36 dp lines, no expand-all, no grouping of calls.
