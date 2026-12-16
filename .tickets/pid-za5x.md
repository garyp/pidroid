---
id: pid-za5x
status: open
deps: []
links: []
created: 2026-12-16T10:40:10Z
type: task
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil, spike]
---
# Hide Tinfoil chat models that cannot call tools

Tinfoil's /v1/models gives each model tool_calling. pi-ai's catalog lists only tool-capable chat models (pi-ai README), but pi-ai's Model has no field for it, so the provider lists a chat model with tool_calling false and its tool calls would fail. Every chat model in the recorded list has it true today. Decide: drop such models in parseModels (runtime-js/src/builtins/tinfoil/provider.ts), or keep them with a note. Owner decision needed.

## Acceptance Criteria

A chat model with tool_calling false is handled as decided, with a test.

