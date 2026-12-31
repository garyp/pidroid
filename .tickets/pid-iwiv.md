---
id: pid-iwiv
status: open
deps: []
links: []
created: 2026-12-23T16:14:16Z
type: chore
priority: 3
tags: [tooling, upstream]
---
# Take the deferred upgrades: Kotlin 2.5, TypeScript 7, Rust 1.100; schemars 1.x when unblocked, oxc 0.164

Left out of the 2026-12-22 upgrade. Ready to try: Kotlin 2.5.0 (check Flutter and AGP support), TypeScript 7 (tsc --noEmit matched 6 in a trial), Rust 1.100. Blocked: schemars 1.x (typify-impl 0.11.0 requires ^0.8.22). oxc 0.164 needs rolldown 1.6.0 (note below).


## Notes

**2026-12-27T02:27:56Z**

2026-12-27 (pid-3l7q): oxc 0.164 is unblocked: rolldown 1.6.0 (2026-12-23) requires oxc ^0.164.0. It has a breaking change for export * from an external in CJS/IIFE/UMD output; check it against PiDroid's bundling. schemars 1.x is still blocked (typify-impl 0.11.0 is the latest).

**2026-12-29T05:40:21Z**

isomorphic-git 1.47.0 is out (2.5.0 ships 1.46.0). Check its release notes and PiDroid's patches and pako alias (runtime-js/build-config.json, docs/agent-memory/dependency-patches.md) before updating.

**2026-12-31T00:52:27Z**

2.6.0 dependency step (2026-12-31): isomorphic-git 1.47.3 is now latest, not taken (patched package, late in the release, and not on the release's bump list). Release notes: 1.47.0 adds protocolVersion to clone, fetch and pull (protocol v2 may help pid-tbu4); 1.47.1 prunes only refs the remote no longer has; 1.47.2 fixes checkout overwriting ignored files and changed symlinks; 1.47.3 fixes the stash list return type. Worth checking the 1.47.1 and 1.47.2 fixes against PiDroid's pull and checkout when updating.
