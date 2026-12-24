---
id: pid-mnef
status: in_progress
deps: []
links: [pid-11ri]
created: 2026-12-24T14:47:35Z
type: bug
priority: 3
tags: [runtime-js]
---
# Record the model usage of Tinfoil web_search answer mode

web_search with mode answer makes its own chat completion request (core runtime-js/src/builtins/tinfoil/websearch.ts answer()) and returns no usage, so its tokens are missing from the conversation's spend. Read the response's usage and return it as the tool result's usage (pi-durable ToolExecutionResult.usage, which lands in pi.usage.tools). No recordUsage needed. If pid-11ri turns answer mode into a subagent first, this is covered.

## Acceptance Criteria

An answer-mode call's tokens show in the conversation's usage

