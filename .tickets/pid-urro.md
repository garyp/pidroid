---
id: pid-urro
status: open
deps: []
links: []
created: 2026-12-16T10:40:10Z
type: task
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil, spike]
---
# Spike: Tinfoil embeddings and PII redaction

Can the agent use nomic-embed-text and qwen-embed-text (/v1/embeddings) and the privacy filter pii-filter (/redact, 'PII span detection and redaction inside a secure enclave')? Owner request 2026-12-16. Tinfoil lists it in /v1/models (recorded in runtime-js/test/fixtures/tinfoil/models.json); the Tinfoil provider (runtime-js/src/builtins/tinfoil/provider.ts) lists only chat models today. Requests must go through the enclave client (enclave.ts) so the body is sealed to the attested enclave, and egress allows only Tinfoil's inference origin. Check pi-ai and Pi Durable for an existing type or pattern first, and say in the findings what upstream offers. Questions: what the agent would do with embeddings (search over notes, memory); whether pi-ai has an embeddings type; whether the PII filter fits as a pre-send redaction step or a tool.

## Acceptance Criteria

A written feasibility finding and follow-up tickets, or a reason not to.

