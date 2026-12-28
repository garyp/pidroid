---
id: pid-ju2j
status: open
deps: []
links: []
created: 2026-12-28T22:06:59Z
type: bug
priority: 3
tags: [runtime-js, ux]
---
# Take off a waiting line that has left the feed window

The feed drops a held run's waiting line by naming it from the watch window (runtime-js/src/ui-feed.ts staleWaiting, sent as stale to ConvHolder::remove). If more than a window of entries (50) arrives while the run is held, or the line was pulled in by Load earlier before the run resolved, the line stays beside the outcome until the held entries are replaced. Cosmetic (pid-i1eq).

