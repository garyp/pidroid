---
id: pid-7zx0
status: open
deps: []
links: []
created: 2026-12-29T13:53:43Z
type: task
priority: 2
parent: pid-4lgq
tags: [limits, owner-observations, core, design, release-2-7]
---
# Stage skills, packages and extension snapshots on disk

Snapshot, skill, package import and own-code caps (2 to 64 MiB, file and entry counts) exist because content is held and shown whole. Design with the software architect alongside pid-8far and the review card work; the verdicts are settled in docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md and 2026-12-28-reviewed-change-design.md. Source: docs/superpowers/references/2026-12-29-limits-audit.md.

## Acceptance Criteria

Sizes are bounded by free storage and reviews are paged.


## Notes

**2026-12-29T23:17:00Z**

Split agreed with the coordinator (2026-12-29): skill and git skill-package import staged on disk stays with the limits-audit thread, after its three fixes; review snapshots on disk go with pid-c5au; paged diffs are with pid-vzsn; package download and unpack go with the npm packages work.

**2026-12-29T23:17:56Z**

2026-12-29, software architect: the snapshot-storage part of pid-7zx0 is done with the skills move (pid-1m5w and pid-a55s), not pid-c5au, so skills are migrated once. Extension and skill snapshot size caps stay until those paths stop reading snapshots whole; own code needs no new storage.

**2026-12-30T09:09:41Z**

Moved to the 2.7.0 skills work (product manager, on the architect's ruling); no longer with the limits-audit thread.
