---
id: pid-kmjn
status: closed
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

**2026-12-28T19:11:23Z**

2026-12-28, from the design's reviewer (spec section 6 step 0b, already in the committed spec): use a release build; load a bundle of about the size the policy code will be (generated code is enough), because the script process starts nearly empty and would look too good; measure the start both cold and right after a kill; report the slowest 5% as well as the median. A phone check follows if a time is over a quarter of its limit, or memory over half its limit (this replaces 'over half' for the two times).

**2026-12-28T19:43:00Z**

2026-12-28: runs now, during 2.5.0; it changes no shipped code. Stays tagged 2.6.0.

**2026-12-28T20:40:00Z**

Measured (docs/superpowers/spikes/2026-12-28-trusted-process-cost.md). Start and message times are within limits; with 1 MB of code, memory is over the 20 MB limit by PSS (22.6 MiB; private 18.3). By the ticket's thresholds a phone check follows (start and memory); recommended with pid-alfp at step 2, with bytecode.
