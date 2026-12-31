---
id: pid-7ej0
status: open
deps: []
links: [pid-it8j]
created: 2026-12-29T14:30:36Z
type: task
priority: 4
parent: pid-4lgq
tags: [limits, owner-observations, core, runtime-js, release-2-8]
---
# Look again at the guards the file layer and git keep in 2.6.0

Guards on a lower-level resource, kept on purpose. Look at each when its measurement changes: 32 MiB for one message and 1 MiB for one chunk of a body (memory of one call; a piece size, no total); readFile of a whole file (the runtime's heap, asked at the time; pid-tvw6 sizes the heap); twice the file in storage for a moment while a file is replaced (the price of keeping the old one whole); 16 open file handles an extension and 64 in all (file descriptors, shared with 256 handles); 60 s of silence from a git server (time without progress; git sends a keepalive every 5 s); 2 GiB for one object made from a delta (storage and CPU against a hostile pack; git makes no deltas for files over 512 MB). It is PiDroid's own limit, and stays in 2.6.0 (docs/superpowers/plans/2026-12-29-files-and-git-scale-with-storage.md, section 4).

## Acceptance Criteria

Each still names its resource and its measurement in the limits audit, or is gone.

