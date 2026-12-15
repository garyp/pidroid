---
id: pid-zilz
status: in_progress
deps: [pid-ckq6]
links: []
created: 2026-12-15T01:14:48Z
type: task
priority: 1
parent: pid-0bg8
tags: [ext-providers, core, runtime-js]
---
# Runtime shim gaps and synchronous node:crypto ECDSA verify

Fatal TextDecoder, Blob as a Request body, redirect:"error", TransformStream/WritableStream/pipeThrough, self === globalThis, and a synchronous node:crypto verify/createVerify/createPublicKey for ECDSA P-256 DER over ring (for NEAR's dcap-qvl). Plan: docs/superpowers/plans/2026-12-14-pidroid-v2-extension-providers.md, Task 8b. Design: spec 'WebCrypto subset and shim gaps'.

