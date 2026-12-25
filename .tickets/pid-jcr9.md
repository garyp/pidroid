---
id: pid-jcr9
status: open
deps: []
links: [pid-a2ta]
created: 2026-12-25T10:12:46Z
type: task
priority: 3
tags: [runtime-js, design]
---
# Let an extension declare requests computed from a call's arguments

The Tinfoil built-in declares its calls' requests with runtime internals (declareCapabilities, netRequest, readsPages in runtime-js/src/approvals.ts), which manifest request templates cannot express: a URL from its settings, a request that depends on the mode, a normalized page list. By owner decision 35 it is therefore core. Making it stand alone needs a public dynamic-declaration API, including who may mark a request always_ask and name pages. Source: docs/superpowers/plans/2026-12-25-tinfoil-fetch-approval.md, open decision 4.

## Acceptance Criteria

A design says whether to add the API; if so, the Tinfoil built-in can declare its requests with it.

