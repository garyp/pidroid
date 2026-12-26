---
id: pid-7lb3
status: open
deps: []
links: []
created: 2026-12-24T22:05:28Z
type: feature
priority: 3
tags: [core, ux, security]
---
# Ask once for the files a checkout or merge removes

The git tool's folder approval (pid-kdt0) covers creating and changing, never removing, so a checkout, merge or pull that removes files asks for each file it removes, and a clone that fails part-way asks before removing the partial clone. Decide whether such an operation may ask once to delete in the folder, or remove what it made itself without asking.


## Notes

**2026-12-24T23:20:43Z**

A call now removes what it created without asking (disk mounts only, forgotten on restart). Left: /shared is not tracked, so a failed clone there asks per file; checkout and merge removals of existing files still ask each.

**2026-12-26T14:49:46Z**

Moved out of the released 2.2.0 epic (pid-40lr) on 2026-12-26, unfinished; it has no parent until it is prioritised.
