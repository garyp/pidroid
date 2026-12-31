---
id: pid-4r18
status: in_progress
deps: []
links: []
created: 2026-12-31T15:57:05Z
type: chore
priority: 2
tags: [tooling, tests, release-2-7]
---
# Keep release journeys from failing on leftovers and ordinary words

2.6.0 retrospective (pid-fjb4). In the 2.6.0 early journey run one stale card left unanswered failed five more journeys (7 of 64 failed, one a real bug, pid-fe05). In the final run PR 498's new use of the word note broke a mocktest note tool search and cost reruns; that search is fixed in PR 500 (pid-smi2), open at the time of writing. Use nonsense search words and dismiss leftover cards between journeys.

## Acceptance Criteria

A journey that fails leaving a card does not fail the next one.

