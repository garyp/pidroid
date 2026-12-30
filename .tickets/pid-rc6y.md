---
id: pid-rc6y
status: in_progress
deps: []
links: []
created: 2026-12-30T16:58:47Z
type: bug
priority: 2
tags: [runtime-js, limits, release-2-6]
---
# A write in place that finds the disk really full leaves the file cut short

vfs_write outside /shared truncates the file and then writes it (core/pidroid-core/src/vfs/ops.rs). PiDroid's 128 MB reserve refuses a write before the file is touched, but when other apps take the reserve meanwhile and the file system itself says ENOSPC, the old content is gone and the new one is partial. This applies to write, edit, envFs writeFile and the small files a git switch writes. The message says storage is full but not that the file is damaged.

## Acceptance Criteria

A write that fails for lack of room leaves the old content, or says that the file is damaged.


## Notes

**2026-12-30T19:07:07Z**

2026-12-30: yes, an existing file can lose its content. vfs_write (core/pidroid-core/src/vfs/ops.rs, write) opens with truncate(true) and then writes, so a real ENOSPC leaves the old content gone and the new content partial; an append keeps the old content. Writes large enough to go in pieces keep the old file until the end. Found by reading the code, not reproduced. P2 for 2.6.0 (product manager's rule: the user's data).
