---
id: pid-6w2b
status: open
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

