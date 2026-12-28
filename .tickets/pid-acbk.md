---
id: pid-acbk
status: open
deps: []
links: []
created: 2026-12-28T11:27:55Z
type: bug
priority: 4
tags: [core, review]
---
# A crash just as a scheduled run ends loses the no-provider notice

runtime-js/src/scheduled-failure.ts posts from Pi Durable's onRunEnd, which is not redelivered after a crash, and a report schedule leaves its own notice to it. The transcript row remains (pid-5ehv review).

