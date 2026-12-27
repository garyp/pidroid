---
id: pid-ejl9
status: open
deps: [pid-ba05]
links: [pid-ep7e, pid-i7dp]
created: 2026-12-14T21:45:15Z
type: task
priority: 3
tags: [core, runtime-js]
---
# Add a minimal Blob to the runtime so isomorphic-git uses native deflate

isomorphic-git 1.45.12 deflates objects with CompressionStream only when its feature test passes, and that test calls new Blob([]).stream() and uses Response (node_modules/isomorphic-git/index.js, testCompressionStream and deflate, around L3702-3768 and L6845-6870). The runtime shim (core/runtime/src/shims/globals.js) has CompressionStream since Phase 7b but no Blob, so writes still use pako. Add a minimal Blob with stream() (and check Response supports what deflate needs), then re-time the git_tool test (core/pidroid-core/tests/git_tool.rs) and re-test the native codec paths, since this makes them live. Source: Phase 7b Task 6 report and review (2026-12-14).


## Notes

**2026-12-27T20:56:03Z**

2026-12-27: src/node-shims/pako.ts now stands between isomorphic-git and pako; it could call the native inflate, giving the speed-up without upstream's feature test (needs a synchronous streaming inflate that reports consumed input).
