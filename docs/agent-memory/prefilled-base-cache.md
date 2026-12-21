---
name: Prefilled base cache after a dist rebuild
description: npm run build leaves dist/base-cache stale; run pidroid-prefill before Rust tests that count base builds
last-checked: 2026-12-19
---

- `npm run build` in `runtime-js` rebuilds `dist/base`, and `dist/base-cache` (the prefilled bytecode cache) then
  no longer matches it. pidroid-core's build warns "runtime-js/dist/base-cache is stale … left out of the base
  archive", and tests that count converter calls fail: `source_install rollback_to_base_only_and_to_an_older_generation`
  asserts 2 builds and sees 3 (the base is built once more).
- Fix: run the prefill as `scripts/test.sh` does, then rebuild the tests:
  `cd core && cargo run --release -p pidroid-core --bin pidroid-prefill --features convert-child,in-process-runtime --
  ../runtime-js/dist/base ../runtime-js/dist` (it needs a release build of pidroid-core, which is slow when cold).
