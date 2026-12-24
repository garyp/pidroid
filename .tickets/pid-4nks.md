---
id: pid-4nks
status: open
deps: []
links: [pid-cogk]
created: 2026-12-24T21:43:18Z
type: chore
priority: 3
tags: [review, core]
---
# Bug-report export: small review leftovers

Split from pid-cogk (2026-12-24), from the review of 6e511d9 and 930268b. None of these leaks a key.

- The -dirty mark on the build's commit is stale for unstaged edits (core/pidroid-core/build.rs).
- An Android property over 91 bytes reads as bionic's placeholder; use __system_property_read_callback (core/pidroid-core/src/ui/debug_info.rs).
- A saved secret that is a common word redacts unrelated text (core/pidroid-core/src/ui/export_bug.rs).

