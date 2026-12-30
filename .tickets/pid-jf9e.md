---
id: pid-jf9e
status: open
deps: []
links: [pid-awkn]
created: 2026-12-30T17:38:56Z
type: bug
priority: 2
parent: pid-4lgq
tags: [runtime-js, limits, release-2-6]
---
# Say plainly that storage is full when a clone runs out at its start or its end

Found by filling storage at 60 points of a whole-history clone on a desktop, 2026-12-30 (PR #471, a_whole_clone_that_fills_storage_says_so_and_leaves_nothing in runtime-js/test/git-checkout.test.mjs). Receiving, making the index and writing the files say 'Your phone's storage is full. ...', and the folder goes in every case. Two short windows give a path instead: writing the first small files of the git folder ('EIO: .../.git/config: ... your phone's storage is full', isomorphic-git's init) and writing the work tree's index ('.../.git/index.lock: ...', writeIndex in runtime-js/src/builtins/git/checkout.ts, after all files are written). pid-awkn changes the same wording for switch, pull and file writes, so do this with it or after it.

## Acceptance Criteria

A clone that runs out of storage at any point says 'Your phone's storage is full.' without a path or an error code, and the test above asserts it for every phase.


## Notes

**2026-12-30T17:47:35Z**

Seen on the real core too, 2026-12-30: clones into small tmpfs disks ended plainly in receiving, in indexing with its table files and in checkout, and left nothing; only the index gave the path. Also misleading there: a checkout of 30,000 small files (about 120 MB on storage) said 'The files need more than 67 kB.', since sizeOfAll stops counting after SIZE_MS. Leave the size out, or say something useful, when it did not finish counting.
