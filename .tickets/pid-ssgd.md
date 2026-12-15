---
id: pid-ssgd
status: closed
deps: []
links: []
created: 2026-12-15T02:44:04Z
type: task
priority: 1
parent: pid-0bg8
tags: [ext-providers, runtime-js, review]
---
# Installed extensions cannot import pi-ai to export a Provider

The spec (Runtime: exporting a Provider) shows an extension doing 'import { createProvider } from "@earendil-works/pi-ai/models"', but runtime-js/build-config.json virtualSpecs and src/virtual-modules.ts list only pi-durable, pi-schema, chord/context and @a2ui/agent. An installed (non-built-in) extension therefore has no way to build a Provider except a hand-made object that passes isProvider. Found in Task 10 while fixing the ext_provider_routes fixtures, which export plain Provider-shaped objects. Decide: add pi-ai's createProvider/envApiKeyAuth/api modules to the import map, or document the plain-object shape. Source: docs/superpowers/specs/2026-12-14-pidroid-v2-extension-providers-design.md, 'Runtime: exporting a Provider'.


## Notes

**2026-12-15T03:39:11Z**

Installed extensions can import pi-ai: root (curated view), models, openai-completions/openai-responses/anthropic-messages lazy APIs; docs and e2e tests in ext_provider_routes.
