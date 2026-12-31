---
id: pid-7q8z
status: open
deps: []
links: []
created: 2026-12-31T11:55:40Z
type: bug
priority: 3
tags: [core, runtime-js, release-2-8]
---
# status of 100,000 files in one folder exceeds a 500 ms CPU slice

git_tool::status_of_100_000_files fails in its first variant (100,000 files in one folder) on the second status call with CpuBudgetExceeded at the test's 500 ms slice (a slow phone), in the 2.6.0 release suite on bf390d55 and again alone on an idle 4-core container. With the default 2 s slice the whole test passes (status with changes 8.5 s flat, 40.5 s nested). Not a regression from 2.5.0, which refused more than 10,000 files. No data is changed: the command fails.


Until this is fixed, the full scripts/test.sh fails this test in its workspace pass.
