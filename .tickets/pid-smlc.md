---
id: pid-smlc
status: closed
deps: []
links: []
created: 2026-12-21T23:10:27Z
type: task
priority: 1
parent: pid-0bg8
tags: [ext-providers, tinfoil, runtime-js]
---
# Tinfoil: adopt the rest of the v2 SDK's recommendations (cache secret, conversation cache key, either pin, report, error categories)

Tinfoil's December 2026 changelog (docs.tinfoil.sh/resources/changelog, 'SDK Updates - New Client API') and tinfoil-js MIGRATION.md. PiDroid already uses tinfoil 2.1.0 and V3 attestation only. What it did not adopt: user_cache_secret in router requests (an enclave client adds none), prompt_cache_key per conversation, a pin that accepts a config registry release for the web-search enclave (repository collateral is to be removed), the report's current verification, config and freshness in tinfoil_status, and the network error category.

## Acceptance Criteria

Each is implemented in runtime-js/src/builtins/tinfoil with a test; npm test passes.

