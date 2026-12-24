---
id: pid-prs1
status: in_progress
deps: [pid-xefg]
links: []
created: 2026-12-13T15:15:41Z
type: bug
priority: 2
external-ref: gh-113
tags: [phase-7, core]
---
# A failed bytecode cache write should not fail the start

pipeline.rs: a failed BytecodeCache put fails the start, so a full disk shows a Retry screen instead of booting. Degrade to running the built code with a warning (final review, Task 8 row).

