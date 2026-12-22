---
id: pid-ydev
status: closed
deps: []
links: []
created: 2026-12-21T20:50:04Z
type: task
priority: 2
parent: pid-ao7l
tags: [release-ci, core]
---
# Discard a bytecode cache of another version instead of refusing it

core/pidroid-core/src/jsbuild/cache.rs: BytecodeCache::open refuses a <data>/js/cache whose version is not CACHE_VERSION with JsDirError::Incompatible (the 'Clear storage' text). The cache is derived data, so under AGENTS.md 'Data compatibility' a release that bumps CACHE_VERSION would break the update for nothing. Wipe and recreate the cache on a version mismatch instead (keeping the refusal for the js data dir itself). Check the other derived stores (prefilled cache at line ~349 already ignores a mismatch) the same way.

## Acceptance Criteria

A cache of another version is discarded and rebuilt; a test covers it.


## Notes

**2026-12-21T22:34:54Z**

Done in PR 152: BytecodeCache::open discards a cache of another version (or an unversioned directory with content) and starts an empty one; test older_cache_layout_is_discarded.
