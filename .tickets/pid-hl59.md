---
id: pid-hl59
status: open
deps: []
links: []
created: 2026-12-31T15:57:04Z
type: chore
priority: 2
tags: [tooling, tests]
---
# Run all of test.sh and report every failure at the end

2.6.0 retrospective (pid-fjb4). In the 2.6.0 release round (12-31, 09:05-12:33) a no-hooks failure stopped the suite, and remote, UI and Android checks were held until about 11:55 by serial reruns and diagnosis.

## Acceptance Criteria

A failure in one section does not stop independent later sections; the exit status and a summary report all failures.

