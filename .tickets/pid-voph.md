---
id: pid-voph
status: closed
deps: []
links: [pid-y6nd]
created: 2026-12-22T02:11:16Z
type: chore
priority: 3
tags: [tests, core]
---
# Find why agent-level tests take about 20 s each on a small runner

On the 2-vCPU Actions runner (run 50924580472) pidroid-core's agent-level integration tests (app, export, codemode, anytype, approvals, ext_*, adversarial_*) took 20-30 s each; pid-ksub saw tests that take about 1 s alone take 20-25 s under a loaded 24-core host. Find where an agent test's time goes under load (agent start, base unpack, runtime child boot, CPU-budget waits) and cut it: every Rust test run, local and CI, gains.


## Notes

**2026-12-23T16:22:40Z**

2026-12-23: full.yml run 51366959504 on the branch: parts took 33-47 min (55-105 before), integration median 2.2 s (25.4 s), p90 12.3 s. One failure, bundle_op memory cap, noted on pid-cuid.
