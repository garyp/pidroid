---
id: pid-unzz
status: open
deps: []
links: []
created: 2026-12-24T16:22:45Z
type: feature
priority: 3
tags: [core, android]
---
# Let move rename files in shared folders

The move tool (pid-omu6) is not offered on /shared: SharedFs (core/pidroid-core/src/vfs/shared.rs) has no rename, so vfs_move answers not_supported there. Delete works on /shared. Android's DocumentsContract has renameDocument and moveDocument, but provider support varies, and moveDocument cannot also rename in one call. Not part of the 2.2.0 release gate.


## Notes

**2026-12-26T14:49:46Z**

Moved out of the released 2.2.0 epic (pid-40lr) on 2026-12-26, unfinished; it has no parent until it is prioritised.
