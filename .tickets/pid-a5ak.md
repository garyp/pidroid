---
id: pid-a5ak
status: open
deps: []
links: []
created: 2026-12-16T13:06:09Z
type: bug
priority: 3
parent: pid-qhj6
tags: [git-source, core, security, limits]
---
# Cap the unpacked size of restored archives

Restore has no per-entry or total unpack size cap for any archive entry, so a crafted or corrupt backup can fill the disk. Add both caps and a clear error. Where: core/pidroid-core/src/export.rs. Source: Task 9 review of branch claude/git-source-editing-1797407902.

