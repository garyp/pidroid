---
id: pid-n77x
status: open
deps: []
links: []
created: 2026-12-16T10:40:10Z
type: task
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil, spike]
---
# Spike: Tinfoil private web search as a tool

Can the 'websearch' entry (type tool, endpoints /v1/chat/completions and /v1/responses, USD 0.05 per request) be exposed to the agent as a search tool? Owner request 2026-12-16. Tinfoil lists it in /v1/models (recorded in runtime-js/test/fixtures/tinfoil/models.json); the Tinfoil provider (runtime-js/src/builtins/tinfoil/provider.ts) lists only chat models today. Requests must go through the enclave client (enclave.ts) so the body is sealed to the attested enclave, and egress allows only Tinfoil's inference origin. Check pi-ai and Pi Durable for an existing type or pattern first, and say in the findings what upstream offers. Questions: how a search request and its results are shaped; whether it is a tool a chat model calls or a model PiDroid calls itself; cost and budget (policy/budget.rs) handling; how it would be offered (built-in tool, extension tool, or code-mode API).

## Acceptance Criteria

A written feasibility finding (what the API does, how to expose it, cost, risks) and a follow-up ticket to build it, or a reason not to.

