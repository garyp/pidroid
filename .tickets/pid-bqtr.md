---
id: pid-bqtr
status: closed
deps: []
links: []
created: 2026-12-31T00:52:29Z
type: task
priority: 1
tags: [review, core]
---
# Re-review the large 2.6.0 changes for over-engineering and shortcuts

Owner request (2026-12-31): large changes that take many hours sometimes end up over-engineered or with unjustified shortcuts. Cursory re-review of the large merges since v2.5.0 (git/files scale, npm packages and the unmerged resolver, reviewed-change and diff review, waiting-on-you and questions, long history and limits, idle trusted process). Judge the final code against what was needed; report only, no code changes.

## Acceptance Criteria

Each area has a verdict with places, and findings worth fixing are ticketed with a 2.6.0 or later call.


## Notes

**2026-12-31T00:58:16Z**

Reviewed npm packages (#435, #466, resolver branch), git/files (#448, #471), review cards and diffs, waiting-on-you, history and limits, tooling, and smaller slow changes. Verdict: about right overall; one shortcut with consequences (pid-9wnb). Tickets: pid-9wnb pid-cpwh pid-cas3 pid-7n5i; notes on pid-wous, pid-w5oz, pid-g9js. Resolver finding sent to the npm thread.
