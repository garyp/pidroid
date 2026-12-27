---
name: PiDroid patches and aliases parts of isomorphic-git
description: Updating isomorphic-git or pako: build-config.json patches its applyDelta and aliases its pako import to a size cap
last-checked: 2026-12-27
---

- `runtime-js/build-config.json` aliases `pako` to `src/pako-capped.ts`, which caps what one git object inflates to,
  and its `patches` make `applyDelta` check the same cap. The build fails when a patched text is gone.
- On an update, check that isomorphic-git still reads through `pako` only (its `DecompressionStream` path was dead in
  1.45.16, pid-ep7e). The patches can go once upstream offers a size limit.
