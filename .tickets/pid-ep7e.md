---
id: pid-ep7e
status: open
deps: [pid-ba05]
links: [pid-ejl9]
created: 2026-12-14T21:45:15Z
type: chore
priority: 3
tags: [upstream, runtime-js]
---
# Report to isomorphic-git that native DecompressionStream is never feature-tested

In isomorphic-git 1.45.12, supportsDecompressionStream is initialised to false and never reset to null, so the feature test never runs and pack parsing always inflates with pako (node_modules/isomorphic-git/index.js around L3718 and L3760). Check the latest upstream source first; if it is still so, open an issue upstream (the owner files it, or a session with access). Once fixed upstream, PiDroid's native DecompressionStream (core/runtime/src/shims/globals.js) would speed up clones. Source: Phase 7b Task 6 report and review (2026-12-14).


## Notes

**2026-12-27T21:33:12Z**

2026-12-27: report too that isomorphic-git has no cap on an object's size (listpack trusts the pack header, applyDelta the delta's). PiDroid aliases pako and patches applyDelta meanwhile (build-config.json, pid-6w2b).
