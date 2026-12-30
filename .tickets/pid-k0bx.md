---
id: pid-k0bx
status: closed
deps: []
links: []
created: 2026-12-30T06:00:54Z
type: bug
priority: 3
tags: [core]
---
# Say when ls leaves out names that are not UTF-8

list_dir (core/pidroid-core/src/vfs/ops.rs) leaves out names that are not UTF-8 and says nothing, so the ls tool, envFs readdir and the /shared walk of grep and find miss them. Upstream listDir returns a bare array, so reporting them needs a new surface. listFiles reports them as notSearched (pid-c4ex). Source: docs/superpowers/plans/2026-12-30-pid-c4ex.md.


## Notes

**2026-12-30T09:09:41Z**

Closed as a duplicate of pid-5k3b.
