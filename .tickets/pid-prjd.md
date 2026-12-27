---
id: pid-prjd
status: closed
deps: [pid-xefg]
links: []
created: 2026-12-13T03:26:17Z
type: feature
priority: 2
external-ref: gh-113
tags: [phase-7, core, ux, release-2-5]
---
# Let the user turn a parked generation back on

A generation parked by the watchdog or by reconcile cannot be reactivated from Settings (known limit; the edits survive as parked files). Build a 'try again' action. Pair with: two OS kills in a row during a code boot count as failed boots; agent-host restart storage errors are classed non-retryable and park a good generation. docs/release/known-limits.md; docs/superpowers/decisions/2026-12-12-phase7-decisions.md.


## Notes

**2026-12-26T08:47:45Z**

Owner, 2026-12-26: docs/release/known-limits.md now lists only major or surprising limits. It keeps only that a set-aside version cannot be turned on again; the two-OS-kills case is recorded here only.

**2026-12-27T21:05:43Z**

2026-12-27: built (jsbuild/retry.rs, Settings Try again, journey J68 ui:set_aside_retry, passed on a run.cloud emulator). A kill counted as a failed boot is recovered by Try again, not prevented. Merge waits for the 2.4.0 tag.
