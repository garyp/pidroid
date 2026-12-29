---
id: pid-1nox
status: closed
deps: []
links: [pid-5sk5]
created: 2026-12-27T21:33:12Z
type: bug
priority: 3
tags: [runtime-js, security, review, release-2-5]
---
# Many large git objects can still use up the CPU slice during a fetch

isomorphic-git yields (onProgress) only when its integer percentage changes, so several objects under the 16 MiB cap (src/pako-capped.ts) can be inflated and hashed in one 2 s slice, which restarts the runtime. A delta of millions of one-byte copy ops is also bounded only by the delta's size. The user has to have typed the repository's address. Deferred review finding of pid-6w2b.

## Acceptance Criteria

A repository of many large compressible objects is fetched or refused without restarting the runtime.


## Notes

**2026-12-28T20:55:51Z**

Fixed by pid-5sk5: every loop pauses. The hostile delta pack clones with a 0.5 s CPU slice (desktop) and on an emulator without a restart.
