---
id: pid-5sk5
status: closed
deps: []
links: [pid-6o70, pid-1nox, pid-859d]
created: 2026-12-28T09:39:23Z
type: feature
priority: 2
tags: [runtime-js, core, ux, owner-observations, release-2-5]
---
# Clone any git repository that fits in storage: no fixed cap on object size

Owner, 2026-12-28: "Do we really need the 16MB cap for git objects? Why can't we support cloning any arbitrary git repository? As long as storage space is available, we should be able to clone the repo."

Today the git tool and Add from git refuse an object over 16 MiB (src/pako-capped.ts, from pid-6w2b; the cap comes from the 2 s CPU slice, not from storage), and a very large clone can run out of the runtime's heap (pid-6o70) or CPU slice (pid-1nox). Those are the app's limits, not the user's.

Product requirements (product manager, 2026-12-28):
1. The only limit on a clone, fetch or checkout the user asked for is free storage. No fixed cap on one object's size, on the pack or on the repository.
2. The protection pid-6w2b added stays in substance: no repository, hostile or just large, may restart or stall the runtime or the app (owner decision 13). Reach that by doing the work in bounded pieces (streaming, yielding, or outside the JavaScript heap), not by refusing a large legitimate file. The user typed the address and is trusted with that choice (owner decision 36).
3. When storage runs out, the clone stops with a plain message that says storage is full (and how much was needed, if known), leaves no half-made folder that looks usable, and the runtime carries on.
4. A long clone shows progress, and Stop ends it cleanly.
5. A file too large for the assistant to read is a matter for the read tools, which say so; it never fails the clone.
6. Add from git for skills may keep a size limit if the implementer shows a reason, with a message that names the limit; say which.
7. If no fixed cap cannot be reached in 2.5.0, say what limit remains, why, and what would remove it, for the owner to decide.

Design with the software architect first; check isomorphic-git's current release (pid-7n1o) and upstream options before building anything custom.

## Acceptance Criteria

On an emulator: a repository with an object well over 16 MiB clones and checks out; a clone larger than free storage fails with the storage message and the runtime keeps running; a hostile pack still cannot restart the runtime. Accepted by product review.


## Notes

**2026-12-28T20:55:51Z**

Device check, 2026-12-28 (run.cloud, Android 16, x86_64; screenshots and result.md in the project files, clone-2.5.0/). Passed: fashion-mnist from GitHub (26 MB file, 47 MB pack) cloned in 2.6 s, then log, edit, add, commit, checkout; torvalds/linux at depth 1 (98,000 files) in 104 s including the approval taps, then add and commit of 3 files and a 55 kB push to the mock server; a 16 GB checkout ended with the storage message, no folder left, the app carried on; the hostile delta pack cloned in 5 s; Stop in the checkout left no folder. Two bugs found and fixed: progress was not shown on the tool's row, and deltas on source files over 8 MiB read their base about a million times (Linux took 505 s). Peak memory was not measured on the device. Waits for product acceptance.

**2026-12-29T00:33:04Z**

Product acceptance and code review are done. Closed with PR #366.
