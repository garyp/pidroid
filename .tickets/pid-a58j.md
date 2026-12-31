---
id: pid-a58j
status: open
deps: []
links: [pid-pqqz]
created: 2026-12-29T23:41:23Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, runtime-js, release-2-8]
---
# Let an extension ask how much storage is free

The git tool walks a commit of any size, and a commit that repeats one small folder can stand for a billion files. Its bound should be the storage that is free, at one block a file. No PiDroid API tells an extension that, so walk.ts (MAX_ENTRIES) has a fixed 10,000,000 files and folders, which is 40 GB at 4 KiB each. Node's fs.promises.statfs is the standard to follow. It is new surface, so the architect sees the design first.

## Acceptance Criteria

pidroid:files has statfs, the walk's bound follows from free storage, and its message says so.

