---
id: pid-pqqz
status: open
deps: []
links: []
created: 2026-12-28T13:58:17Z
type: bug
priority: 2
tags: [release-2-5, runtime-js]
---
# Keep add, commit and status working on a repository with many files

isomorphic-git parses the whole git index in one go. In a spike (desktop, default heap and CPU slice, 2026-12-28) add restarted the runtime at 10,000 files (5,000 worked), commit took 21 s at 10,000 and status failed at 60,000. Whether main behaves the same is not verified. Needs an index reader and writer that work in pieces. Related: pid-5sk5.

## Acceptance Criteria

add, commit and status on a repository with 100,000 files finish or refuse with a message, without restarting the runtime.

