---
id: pid-qaov
status: open
deps: []
links: [pid-ruzu]
created: 2026-12-29T14:30:36Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, core, runtime-js, release-2-7]
---
# List a folder of any size in pages

One folder's listing crosses in one message of at most 32 MiB, at about 128 bytes a file, so a folder of more than about 250,000 files cannot be listed (memory of one call; measured 2026-12-29: 100,000 files are 12.8 MB of JSON). Give vfs_list pages, as Pi Durable's openDirReader allows. Listing the whole folder in Rust first would only move the memory, so keep the order with a sort in pieces or no order. It is PiDroid's own limit, and stays in 2.6.0 (docs/superpowers/plans/2026-12-29-files-and-git-scale-with-storage.md, section 4).

## Acceptance Criteria

openDirReader over a folder of 1,000,000 files gives them all with bounded memory; git status works there.


## Notes

**2026-12-30T00:52:26Z**

2026-12-30, measured with pid-pqqz: 200,000 files in one folder pass (git status 15 s, checkout 36 s in a debug build), and 300,000 exhausted the heap and restarted the runtime, so vfs_list now refuses more than 200,000 with a message. Reading a listing is one step of the CPU slice: 0.37 s for 100,000 files on a desktop. On a phone four times slower, about 135,000 files would end the 2 s slice and restart the runtime. Pages solve both.
