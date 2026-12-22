---
id: pid-oafl
status: closed
deps: []
links: []
created: 2026-12-22T12:57:18Z
type: bug
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil]
---
# Tinfoil enclave: one call signal shared by overlapping calls

Enclave keeps the signal of the call now sealing a request or checking status in one field (runtime-js/src/builtins/tinfoil/enclave.ts #callSignal), so the attestation fetch is named after a call to egress. If two calls to one enclave overlap (two searches, or a search and tinfoil_status), the later call's signal replaces the earlier's: the earlier call's attestation card is attributed to the later call and its verification is cancelled when the later call ends. Rare in practice. Fix: carry the signal through the verification (a per-call client wrapper or a per-request attestation context) or serialise verification per enclave. Found in the code review of the status change.

## Acceptance Criteria

Two overlapping calls each get their own attestation card attributed to themselves, tested.

