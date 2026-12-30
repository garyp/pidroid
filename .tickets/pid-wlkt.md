---
id: pid-wlkt
status: open
deps: []
links: []
created: 2026-12-30T14:31:36Z
type: bug
priority: 3
tags: [runtime-js, review, release-2-6]
---
# Wait for a stopped clone's writes made before checkout

A Stop answers a write at once while the host still carries it out (runtime-js/src/vfs-env.ts). checkoutNew waits for its writes, but a clone's writes before it still carry the stop signal: the unfinished-clone mark, isomorphic-git's own files and the pack being received (one write at a time, through an open handle), all in runtime-js/src/builtins/git/. A Stop during one of them could in principle have it carried out after intoNewFolder has removed the folder, and so recreate it. Found by reading (PR #468, 'Not covered'), not reproduced.

## Acceptance Criteria

A Stop at any write of a clone leaves no folder behind, with a Node test.

