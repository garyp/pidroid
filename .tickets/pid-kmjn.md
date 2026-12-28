---
id: pid-kmjn
status: open
deps: []
links: []
created: 2026-12-28T16:56:52Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, android, security, owner, release-2-6]
---
# Trial on a phone: a second confined JavaScript process beside the runtime

From the independent review of docs/superpowers/specs/2026-12-28-trusted-side-design.md (section 6): before the kernel and policy split is planned in detail, try on a real phone whether a second confined JavaScript process starts fast enough and fits in memory next to the runtime, the script child and a local model. If it fails, the plan for the trusted side changes. Build a small test build that starts such a process and reports start time and memory; the owner runs it once on the Pixel (no emulator can stand in for memory beside a local model). Keep what the owner has to do to one install and one reading.

## Acceptance Criteria

Start time and memory recorded on a phone, with a yes or no on the design's assumption.

