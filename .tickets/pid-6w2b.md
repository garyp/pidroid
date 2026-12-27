---
id: pid-6w2b
status: closed
deps: []
links: [pid-vl6x]
created: 2026-12-27T04:24:43Z
type: bug
priority: 3
tags: [runtime-js, security, release-2-5]
---
# A hostile repository can exhaust the runtime heap during a skill fetch

The fetch caps the response at 32 MB, but isomorphic-git inflates objects without a cap, so a crafted pack can use up the runtime's heap while Add from git reads it. The user has to have typed that address. Deferred review finding of pid-vl6x.

## Acceptance Criteria

A fetch of a highly compressible oversized object fails with a message and the runtime keeps running.


## Notes

**2026-12-27T20:56:03Z**

Fixed with the architect's choice: isomorphic-git's pako import is aliased (build-config.json shims) to src/pako-capped.ts, which caps one object at 16 MiB. No dependency text is patched. The cap is set by the 2 s CPU slice, not the heap: on a desktop release build a single 16 MiB object fetched, and 24 MiB of source text already ran out of CPU. An oversized delta is refused by the heap cap in one allocation and the runtime goes on, so applyDelta needs no patch (skills_git.rs covers both). No running total: objects are released as they are read.

**2026-12-27T21:33:12Z**

Review correction: a delta over the heap cap was not survived, it restarted the runtime. applyDelta is therefore patched as well (build-config.json patches), which replaces the earlier note's 'needs no patch'. The cap also covers the git tool: it refuses to read an object over 16 MiB.
