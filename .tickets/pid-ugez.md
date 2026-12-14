---
id: pid-ugez
status: open
deps: [pid-xefg]
links: []
created: 2026-12-14T03:15:50Z
type: bug
priority: 2
external-ref: gh-113
tags: [phase-7, core, security]
---
# Keep text written by untrusted JS out of trusted notices

The SourceEditsParked notice (agent.rs reconcile_after_update) includes the candidate's failure_text(), which holds smoke-step details written by the candidate's JS; SourceInstallFailed can carry runtime text the same way. It is cleaned and capped at 200 characters but sits in a trusted Inbox notice. Fix: a fixed sentence plus 'details are in /workspace/src-parked/PARKED.md' (final review M3).

