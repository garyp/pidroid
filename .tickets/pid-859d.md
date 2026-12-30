---
id: pid-859d
status: closed
deps: []
links: [pid-5sk5]
created: 2026-12-28T16:04:21Z
type: feature
priority: 2
tags: [runtime-js, owner-observations, limits, release-2-6]
---
# Clone a git history of more than 1.5 million objects

The git tool refuses a pack of more than 1,500,000 objects from its header (docs/superpowers/plans/2026-12-28-git-packs-in-the-extension.md, sections 3 and 4): the tables it indexes with are kept in memory, about 49 bytes an object, and the runtime's heap is 256 MiB. So the full history of Linux cannot be cloned; depth 1 can. To lift the limit, keep the tables in files. Related: pid-5sk5. The priority is a placeholder for the product manager to set.

## Acceptance Criteria

The full history of torvalds/linux clones, or stops only for lack of storage, without restarting the runtime.


## Notes

**2026-12-30T14:39:09Z**

The full history of torvalds/linux clones on a desktop: 12,226,791 objects in 54 min, 168 MiB at most, with an index the same as git's. Numbers in docs/superpowers/plans/2026-12-29-files-and-git-scale-with-storage.md, section 2 D. Not run on an emulator or a phone.

**2026-12-30T16:42:29Z**

Cloned the whole history of rust-lang/rust (3,633,756 objects) on a run.cloud emulator in about 8 minutes; log, status and switching to a commit of 2015 and back work, and Stop leaves nothing. Not run on a phone.
