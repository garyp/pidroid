---
id: pid-kmjn
status: open
deps: []
links: []
created: 2026-12-28T16:56:52Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, android, security, tests, release-2-6]
---
# Measure the code mode script process, to check a second JavaScript process is affordable

docs/superpowers/specs/2026-12-28-trusted-side-design.md, section 6 step 0b: before the kernel and policy split is planned in detail, check that a second confined JavaScript process starts fast enough and fits in memory. The app already runs one, the script child of code mode, so no special build and nothing from the owner is needed. On a run.cloud emulator, measure that process: start time, the time for one question and answer across the process boundary, and its memory beside the runtime.

Limits named beforehand (the architect's judgment, not measured needs): start under 300 ms, one question and answer under 5 ms at the median, under 20 MB resident when idle. A check on a phone follows only if a number is over half its limit, since an emulator shows neither a phone's slower processor nor how Android reclaims memory under pressure. The case beside a local model waits until local models are in use.

## Acceptance Criteria

The three numbers recorded from an emulator against their limits, with a yes or no on the design's assumption, and a phone check asked for only if a number is over half its limit.

## Notes

**2026-12-28T19:10:00Z**

2026-12-28: changed from a trial on the owner's phone with a special build to this measurement. The owner asked why a phone trial was needed when code mode already runs a second JavaScript process (relayed by the architect, who agreed with the coordinator to replace it). The owner tag is removed.
