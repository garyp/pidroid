---
id: pid-dnwu
status: in_progress
deps: []
links: [pid-1m5w, pid-a55s]
created: 2026-12-30T02:04:59Z
type: task
priority: 2
tags: [core, release-2-6]
---
# Guard the diff comparison against the app being killed for memory

The paged diff compares a pair of files when an estimate fits a quarter of the device's memory (review/diff.rs). That can exceed what Android lets the app take, and a comparison that gets the app killed would be tried again at the next start. Unreachable while snapshots are capped; needed when the caps go: record that a comparison started, and treat the file as too large to compare if the process died in it. (Software architect on PR 438, 2026-12-30.)

