---
id: pid-hlxb
status: open
deps: []
links: []
created: 2026-12-15T03:56:24Z
type: bug
priority: 2
parent: pid-0bg8
tags: [ext-providers, review, security]
---
# A built-in a newer APK adds can share an installed extension's provider id

Final review of the extension-providers branch (2026-12-15). No check runs at boot or after a build install when a newer APK ships a built-in declaring a provider id an installed extension already declares. boot_providers lists both; JS ProviderSet.apply keeps the last (the installed extension's Provider) while Rust Registry::ext() and the key binding use the first (the built-in's), and the routes are the union. So the installed extension's code serves under the built-in's key. Fix: on a derived-facts change, turn off (or refuse) an installed extension whose provider id a built-in declares, and say so in Settings.

## Acceptance Criteria

A test boots with a built-in and an installed extension declaring one id: the installed extension is off, its provider is not registered, and the built-in's provider serves.

