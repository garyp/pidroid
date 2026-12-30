---
id: pid-awkn
status: closed
deps: []
links: [pid-ruzu, pid-pqqz, pid-jf9e]
created: 2026-12-30T07:27:56Z
type: bug
priority: 2
tags: [runtime-js, limits, release-2-6]
---
# Say plainly that storage is full when a git switch, pull or file write runs out

Seen on a run.cloud emulator, 2026-12-30 (PR #448). When storage fills during a git checkout, the error is "EIO: /workspace/many/.git/tmp_file_...: PiDroid keeps 128 MB free for its own data: your phone's storage is full": it shows an error code and a temporary file nobody knows. A clone says "Your phone's storage is full. The files need 16.0 GB." (checkout.ts); switch.ts has no such message. Nothing is lost: the branch stays, no file is half written, and the same command finishes once there is room. Also, envFs gives a full disk the code EIO, where Node gives ENOSPC (owner decision 39: a Node-shaped API follows Node). An extension can only tell by the message's ending.

## Acceptance Criteria

A switch, pull, merge or file write that runs out of storage says so in the same plain sentence as a clone ("Your phone's storage is full."), without an error code or a temporary path, and envFs rejects a full disk with code ENOSPC.


## Notes

**2026-12-30T09:35:59Z**

Product manager, 2026-12-30: P2 for 2.6.0. A switch, a pull and a file write (the write and edit tools, envFs) use the same plain sentence as a clone.
