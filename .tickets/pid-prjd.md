---
id: pid-prjd
status: open
deps: [pid-xefg]
links: []
created: 2026-12-14T03:15:50Z
type: feature
priority: 2
external-ref: gh-113
tags: [phase-7, core, ux]
---
# Let the user turn a parked generation back on

A generation parked by the watchdog or by reconcile cannot be reactivated from Settings (known limit; the edits survive as parked files). Build a 'try again' action. Pair with: two OS kills in a row during a code boot count as failed boots; agent-host restart storage errors are classed non-retryable and park a good generation. docs/release/known-limits.md; docs/superpowers/decisions/2026-12-12-phase7-decisions.md.

