---
id: pid-6bfk
status: open
deps: [pid-h224]
links: []
created: 2026-12-31T16:50:55Z
type: task
priority: 2
parent: pid-sov5
tags: [phase-10, security, release-2-7, owner-observations, core, android, runtime-js]
---
# Trusted process 1: serve events, services and restarts

Task 7 of docs/superpowers/plans/2026-12-31-trusted-side-split.md (design step 2, 4.5). The frames carry events, kernel services and cancels, several at once; the supervisor becomes the connection that starts the process again and asks once more; runtime-js/trusted becomes TypeScript built into the bundle. Used by tests only: no decision goes to it yet. Includes pid-lul8 and pid-i84h. Its detailed plan is written after task 5.

## Acceptance Criteria

Against the real child process: overlapping events, a nested service, a cancel, a kill and a hang each end as the plan's table says; a bundle that does not load fails loudly. The time the process adds to a clone of a few thousand files and to a large listFiles is measured on the emulator before task 9 (pid-s3hr) is planned; over 10% of the job goes to the software architect.

