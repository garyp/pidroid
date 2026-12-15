---
id: pid-c3pu
status: open
deps: []
links: []
created: 2026-12-15T15:08:04Z
type: chore
priority: 1
tags: [runtime-js, security, upstream, tooling]
---
# Clear the zod advisory that fails npm-audit (GHSA-mrhx-c7xc-m3w5)

npm audit --omit=dev in runtime-js reports a high advisory for zod <4.6.6 (GHSA-mrhx-c7xc-m3w5: memory exhaustion validating oversized constrained collections). runtime-js has zod 3.25.76 through @a2ui/web_core 0.17.0 (and zod-to-json-schema) and @earendil-works/pi-ai 1.8.0 (@anthropic-ai/sdk 0.129.0), the same as main, so scripts/test.sh's npm-audit section fails on main too. Seen 2026-12-15 while adding tinfoil to runtime-js (PR #116), which does not change zod. Check whether the upstreams have releases on zod 4.6.6+, or whether a fixed 3.x exists or an override is safe.

## Acceptance Criteria

npm audit --omit=dev --audit-level=high in runtime-js reports nothing, without an unsafe override.

