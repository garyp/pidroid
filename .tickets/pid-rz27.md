---
id: pid-rz27
status: open
deps: []
links: []
created: 2026-12-15T06:39:17Z
type: chore
priority: 3
tags: [tests, runtime-js]
---
# conformance_bundle_fresh fails after a comment-only edit to runtime-js/src

core/pidroid-core/tests/storage_conformance.rs conformance_bundle_fresh compares mtimes: dist/agent must be newer than everything under runtime-js/src. The bundler (runtime-js/build.mjs runBundler) does not rewrite unchanged output, so an edit that leaves the bundle identical (a comment) makes the test fail with 'stale dist' even after npm run build. Seen at the Phase 7c phase end (2026-12-15), worked around by touching dist/agent. Fix: have the build touch its outputs (or write a stamp file) on every run, or compare against inputs.json content hashes instead of mtimes.


## Notes

**2026-12-15T09:15:27Z**

dist/conformance.mjs has the same problem: after a rebase (which resets src mtimes) npm run build:conformance leaves it untouched and the test fails.

**2026-12-19T04:00:46Z**

Seen again at the Phase 8 phase end (2026-12-19): a comment-only change in ext-run/index.ts left dist/agent unchanged; worked around by touching dist/agent.
