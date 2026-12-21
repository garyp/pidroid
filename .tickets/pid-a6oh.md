---
id: pid-a6oh
status: open
deps: []
links: []
created: 2026-12-21T23:13:02Z
type: bug
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil, runtime-js]
---
# Tinfoil: a cancelled call can block the enclave for 15 seconds

Found by reading the code (not reproduced) during pid-smlc. In runtime-js/src/builtins/tinfoil/enclave.ts the first attestation fetch follows the signal of the call that caused it. If the user stops that call, the client's creation fails and is remembered for FAILURE_MS (15 s), so the next request fails at once with 'Could not check the Tinfoil enclave' though nothing is wrong. A caller's own cancellation should not be remembered. Mind that #callSignal is shared by concurrent calls.

## Acceptance Criteria

A test stops the first call during attestation and the next request succeeds.

