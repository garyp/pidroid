---
id: pid-rc6y
status: closed
deps: []
links: [pid-v4do]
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

**2026-12-30T20:06:44Z**

Fixed for vfs_write on the disk mounts: new content is staged and renamed over the file (mode kept), a failed append is cut back, a failed new file does not appear. /shared is unchanged: a failed replace can damage the document, says so and keeps the new content in /workspace/recovered. Not covered: appendFile over 32 MiB keeps the pieces before the failing one; writer handles opened with r+, w or a write in place, as Node does. Real-ENOSPC test: a_full_file_system_keeps_the_old_content (ignored: needs root).

**2026-12-30T22:12:38Z**

2026-12-30, review: vfs_write does not sync the replacement (a write in place did not either, and vfs_flush is what makes one durable). 2,000 overwrites of 8 KiB on ext4: truncate and write 0.35 s, staged 0.69 s, staged with fsync 1.49 s; not measured on a phone.
