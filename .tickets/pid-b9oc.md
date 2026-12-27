---
id: pid-b9oc
status: closed
deps: []
links: []
created: 2026-12-16T11:22:39Z
type: bug
priority: 2
tags: [tests, providers, release-2-5]
---
# providers_runtime debug_model_provider_follows_conversation fails

Seen 2026-12-16 in a cloud session: cargo test -p pidroid-core --features test-hooks --test providers_runtime debug_model_provider_follows_conversation fails on its own, with and without the Tinfoil start-gate change (PR 136), so it was already failing. The assertion that fails is a left == right count of requests (0 against 1) after the test provider's POST to /v1/pidroid-test/classify. Not diagnosed; may be environment-specific (no cargo-nextest, run with cargo test).

## Acceptance Criteria

The test passes in a cloud session, or the ticket says why it fails there only.


## Notes

**2026-12-27T21:41:14Z**

2026-12-27 cause: pidroid-codemode was not built (cargo test -p pidroid-core does not build it), so the script fails and sends no classify request. The test setup now says which binary is missing.
