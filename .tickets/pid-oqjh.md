---
id: pid-oqjh
status: open
deps: []
links: []
created: 2026-12-31T03:11:02Z
type: chore
priority: 3
tags: [tests, runtime-js]
---
# Measure the CPU slice of a fetch answer with nearly 8 MB of lines

git/iso.ts refuses more than 8 MB of lines before a pack, but hands what is under that to isomorphic-git, which parses all the lines itself. Its CPU slice for such an answer (about 160,000 shallow lines) has not been measured. Source: work on pid-wous, 2026-12-31.

