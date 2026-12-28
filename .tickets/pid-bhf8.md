---
id: pid-bhf8
status: open
deps: []
links: []
created: 2026-12-28T11:27:55Z
type: bug
priority: 4
tags: [ui, review]
---
# Smaller folded-run gaps left after the 2.5.0 polish

Left from pid-1faf: opening or closing a run can drift with tall rows and builds many rows in one frame on a 200-step run (_toggleSteps); a nested call of a nested call that asks leaves the listed child not reading 'Waiting for you' (needs a parent map in the feed; the outer row says it).

