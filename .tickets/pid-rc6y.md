---
id: pid-rc6y
status: open
deps: []
links: []
created: 2026-12-30T16:58:47Z
type: bug
priority: 3
tags: [runtime-js, limits]
---
# A write in place that finds the disk really full leaves the file cut short

vfs_write outside /shared truncates the file and then writes it (core/pidroid-core/src/vfs/ops.rs). PiDroid's 128 MB reserve refuses a write before the file is touched, but when other apps take the reserve meanwhile and the file system itself says ENOSPC, the old content is gone and the new one is partial. This applies to write, edit, envFs writeFile and the small files a git switch writes. The message says storage is full but not that the file is damaged.

## Acceptance Criteria

A write that fails for lack of room leaves the old content, or says that the file is damaged.

