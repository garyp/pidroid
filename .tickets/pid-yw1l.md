---
id: pid-yw1l
status: open
deps: [pid-xefg]
links: []
created: 2026-12-14T03:15:50Z
type: bug
priority: 2
external-ref: gh-113
tags: [phase-7, core]
---
# Treat a describe timeout with an overlay active as a code fault

DESCRIBE_TIMEOUT (60 s, pipeline.rs) ends as Unavailable, so a top-level await that never settles is retryable and the watchdog forgives it; each Retry costs 60 s and the generation never parks. Reachable via a restored backup or a same-commit dirty dev build. Fix: with an overlay active, treat it as Rejected, as the sandbox's TimedOut already is (final review M4).

