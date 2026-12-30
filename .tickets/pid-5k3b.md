---
id: pid-5k3b
status: open
deps: []
links: [pid-c4ex]
created: 2026-12-30T05:08:10Z
type: bug
priority: 4
tags: [limits, core, runtime-js]
---
# Say that ls left out names that are not UTF-8

Listing a directory (core/pidroid-core/src/vfs/ops.rs list; vfs/shared.rs does likewise) silently skips entries whose name is not UTF-8, since the virtual file system can't name them. Upstream's listDir returns only the entries, so it has no way to say that some were left out; saying it needs an upstream change or a PiDroid addition. pid-c4ex covers saying what is cut elsewhere, including grep and find (vfs/list.rs).

## Acceptance Criteria

A listing that left entries out says so to whoever reads it.

