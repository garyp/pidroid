---
id: pid-1vqn
status: open
deps: []
links: []
created: 2026-12-29T13:53:43Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, core, release-2-8]
---
# Base storage and cache quotas on free space

The conversation database has a fixed 2 GiB quota (what the user sees there is not checked) and there is no conversation deletion (pid-j4j6); the media cache is a fixed 512 MiB. Restore caps (pid-a5ak) should check free space. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

Quotas follow free storage with a reserve, and running out says so.


## Notes

**2026-12-29T14:30:36Z**

2026-12-29: 2.6.0 puts one storage reserve in the core's file layer (disk_space.rs RESERVE_BYTES and DiskSpace::claim; plan 2026-12-29-files-and-git-scale-with-storage.md, sections 2.A and 4). Quotas here should use the same call, and look again at its number with measurements from a phone.
