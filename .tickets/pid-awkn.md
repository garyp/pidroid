---
id: pid-awkn
status: open
deps: []
links: [pid-ruzu, pid-pqqz]
created: 2026-12-30T07:27:56Z
type: bug
priority: 3
tags: [runtime-js, limits]
---
# Say plainly that storage is full when a git switch or pull runs out

Seen on a run.cloud emulator, 2026-12-30 (PR #448). When storage fills during a git checkout, the error is "EIO: /workspace/many/.git/tmp_file_...: PiDroid keeps 128 MB free for its own data: your phone's storage is full": it shows an error code and a temporary file nobody knows. A clone says "Your phone's storage is full. The files need 16.0 GB." (checkout.ts); switch.ts has no such message. Nothing is lost: the branch stays, no file is half written, and the same command finishes once there is room. Also, envFs gives a full disk the code EIO, where Node gives ENOSPC (owner decision 39: a Node-shaped API follows Node). An extension can only tell by the message's ending.

## Acceptance Criteria

A switch, pull or merge that runs out of storage says so without a code or a temporary path, and envFs rejects a full disk with code ENOSPC.

