---
id: pid-ur1o
status: open
deps: []
links: []
created: 2026-12-29T15:13:13Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, core, runtime-js, owner-observations]
---
# Page the file listing of grep and find, and filter by glob during the walk

vfs_list_files stops at 50,000 entries, 4 MiB of paths or 10 s (core/pidroid-core/src/vfs/list.rs) and grep and find say so, but cannot reach the rest; find's glob and grep's glob are applied after the bounds, so matching files past them are missed. Owner decision 40. Source: docs/superpowers/references/2026-12-29-limits-audit.md row 9.

## Acceptance Criteria

grep and find reach every file of a large tree; the glob does not count against the bounds; Stop ends the walk in place of the 10 s.

