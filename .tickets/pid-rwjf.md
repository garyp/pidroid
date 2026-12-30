---
id: pid-rwjf
status: closed
deps: []
links: []
created: 2026-12-30T03:13:09Z
type: bug
priority: 1
tags: [core, git]
---
# Clone fails when the first file written in a folder is over 1 MiB

A clone streams a file over 1 MiB to its place without making its folder, so the clone ends with ENOENT when no smaller file made the folder first (Linux: drivers/gpu/drm/amd/include/asic_reg/dpcs). Node's fallback for open makes the folder, so JS tests cannot show it; clones_a_file_of_300_mb does, on the real file layer.

No release has this: it was introduced and fixed on claude/project-thread-ho193m, and v2.5.0 did not ship it.
