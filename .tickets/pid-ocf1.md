---
id: pid-ocf1
status: open
deps: []
links: []
created: 2026-12-16T10:40:10Z
type: task
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil, spike]
---
# Spike: Tinfoil private document processing as a tool

Can 'doc-upload' (type document, endpoint /v1/convert/file, USD 0.05 per request) convert a user's file to text for the agent? Owner request 2026-12-16. Tinfoil lists it in /v1/models (recorded in runtime-js/test/fixtures/tinfoil/models.json); the Tinfoil provider (runtime-js/src/builtins/tinfoil/provider.ts) lists only chat models today. Requests must go through the enclave client (enclave.ts) so the body is sealed to the attested enclave, and egress allows only Tinfoil's inference origin. Check pi-ai and Pi Durable for an existing type or pattern first, and say in the findings what upstream offers. Questions: file size limits; how a file reaches the enclave from the app's VFS or attachments; sealed multipart upload through the enclave client; output format; how the agent would call it (tool or code-mode API).

## Acceptance Criteria

A written feasibility finding and a follow-up ticket to build it, or a reason not to.

