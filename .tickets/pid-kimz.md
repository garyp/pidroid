---
id: pid-kimz
status: open
deps: [pid-0bg8, pid-0q79]
links: []
created: 2026-12-14T21:37:02Z
type: task
priority: 3
tags: [ext-providers, runtime-js]
---
# Move Tinfoil and NEAR AI from built-ins to installed extensions

Owner, 2026-12-14: Tinfoil and NEAR AI should eventually be installed extensions rather than built-ins. That waits until installed extensions can install npm packages (an installed extension's imports resolve only its own files, pidroid:* and the import map: core/pidroid-core/src/ext/loader.rs resolve). Phase 9 brings npm resolution on the phone. Design: docs/superpowers/specs/2026-12-14-pidroid-v2-extension-providers-design.md, Built-in providers.


## Notes

**2026-12-28T12:58:16Z**

Tinfoil's move is part of pid-0q79; what is left here is NEAR AI.
