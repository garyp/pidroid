---
name: PiDroid patches and aliases parts of isomorphic-git
description: Updating isomorphic-git or pako: build-config.json patches its object reads and index loops, and aliases its pako to a size cap; Node tests need agent true to see patches
last-checked: 2026-12-30
---

- `runtime-js/build-config.json` aliases `pako` to `src/pako-capped.ts`, which caps what one git object inflates to,
  and its `patches` make `applyDelta` check the same cap. The build fails when a patched text is gone.
- On an update, check that isomorphic-git still reads through `pako` only (its `DecompressionStream` path is dead in
  1.46.0, pid-ep7e). The patches can go once upstream offers a size limit.
- The git extension reads objects itself: the patches at the top of `_readObject`, `hasObject` and `_expandOid` ask
  `objects` on the tool's `fs` (`src/builtins/git/iso.ts`), not `cache`, because several commands start an empty `cache`.
  On an update, look for new ways to a pack (`readPackIndex`, `loadPackIndex` callers) and new index loops;
  `no_command_reads_a_pack_whole` and `each_patched_text_occurs_once` in `test/git-objects.test.mjs` cover the known ones.
- Two more patches pause in the loops of `GitIndex.fromBuffer` and `toObject`, which have no I/O, and one has
  `toObject` sort the index once instead of three times, all before its first pause.
- `_walk`'s default `iterate` is patched to walk a folder's children 500 at a time, with a pause between, so a wide
  folder does not take one CPU slice. A new caller that passes its own `iterate` gets no pauses from it.
- `_push` and `_pack` ask the same hook for `newObjects` and `pack` (`src/builtins/git/trees.ts`, `pack-write.ts`), which
  only `push` gets: `pack` gives a function that makes the pack's bytes, and `http.ts` calls it for each try. The tool runs
  `packObjects` itself. `test/git-push.test.mjs` counts what a push sends.
- `mergeTree` gives its work to the hook's `mergeTree` (`src/builtins/git/merge.ts`), with `mergeFile` to merge one text,
  and `_merge` and `_cherryPick` then do not load the index. The tool moves the files, the index and the branch itself
  (`commitMerged` and `moveTo` in `src/builtins/git/index.ts`).
- `git.*` calls that share a `cache` share the index they loaded, also one that `withIndex` made up: give the next call
  its own `cache` when it has to read the real one.
- isomorphic-git's memory and CPU on an index grow with the length of the paths and the files in one folder, not only
  with the number of files: measure a new limit with paths of 150 bytes too.
- isomorphic-git holds a lock on a ref while it writes it, so an `fs.writeFile` of ours that resolves that ref waits for
  itself forever.
- `bundleNode` applies patches only with `agent: true` (add `nodeExternal: true` for `NodeExecutionEnv`). A plain bundle
  runs unpatched isomorphic-git and passes most tests anyway.
