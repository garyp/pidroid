---
id: pid-za5x
status: closed
deps: []
links: []
created: 2026-12-16T10:40:10Z
type: task
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil, spike]
---
# Keep Tinfoil chat models that cannot call tools, without tools

Tinfoil's /v1/models gives each model tool_calling. pi-ai's catalog lists only tool-capable chat models (pi-ai README), but pi-ai's Model has no field for it, so the provider lists a chat model with tool_calling false and its tool calls would fail. Every chat model in the recorded list has it true today. Decide: drop such models in parseModels (runtime-js/src/builtins/tinfoil/provider.ts), or keep them with a note. Owner decision (2026-12-16): do not hide them; a conversation without tools still works. The provider leaves the tool declarations out of requests to such models.

## Acceptance Criteria

A chat model with tool_calling false is handled as decided, with a test.


## Notes

Done: the provider's stream wrapper drops `toolsAdded`/`toolsRemoved` from system messages for models the last list marks `tool_calling: false`. Tool calls and results already in the transcript are still sent.
