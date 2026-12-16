---
id: pid-1b9b
status: closed
deps: []
links: []
created: 2026-12-16T09:30:04Z
type: feature
priority: 2
parent: pid-0bg8
tags: [ext-providers]
---
# Manual refresh button for a provider's model list

Owner request 2026-12-16 while testing Tinfoil: Settings > Providers should have a button that refreshes a provider's model list on demand (the runtime refreshes only at boot and when a key changes: ProviderSet.#refreshModels in runtime-js/src/providers.ts). Needs a Rust App/Agent call into the runtime, a frb API entry (regenerate bindings) and a Dart button on the provider card. Needs Flutter in the environment to build and test.

## Acceptance Criteria

A provider card has a Refresh models button; it refetches the list, updates the model count and reports a failure.


## Notes

**2026-12-16T11:44:49Z**

Settings > Providers > an extension provider has a Refresh models button (Agent::refresh_models, refreshProviderModels export).

**2026-12-16T12:55:33Z**

Emulator (run.cloud, x86_64 dev build, 2026-12-16): Tinfoil with a dummy key, Refresh models took the list from 0 to 8 models and showed 'Models refreshed.'. The button is off with no key.
