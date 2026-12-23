---
id: pid-t7gy
status: open
deps: []
links: [pid-y6nd]
created: 2026-12-22T02:11:16Z
type: bug
priority: 3
tags: [tests, core, flaky]
---
# attachments many_large_images_keep_working times out on a 2-vCPU runner

Failed in run 50924580472 (2-vCPU ubuntu-latest, Rust workspace pass) after 30.4 s, its time limit, under full-suite load. pid-ksub (closed) saw the same test fail with RuntimeRestarted on a loaded 24-core host, fixed by a larger CPU slice for conformance runtimes. Check whether this test's bound needs the timing group or a larger budget (core/.config/nextest.toml, docs/agent-memory/test-timing.md).


## Notes

**2026-12-22T18:31:55Z**

2026-12-22: failed in the Full test suite on PR #164 (run 51114496618, Rust part 4 of 4, dependency upgrade); passed 3/3 locally. (CpuBudgetExceeded on turn 0.)

**2026-12-23T16:22:40Z**

2026-12-23: pid-voph (PR #168) cut pidroid-core integration tests' median from 25 s to 2.2 s on the 2-vCPU runner (run 51366959504), so far less CPU contention per part; this test passed there. Recheck after #168 merges before raising its budget.
