---
id: pid-2jgo
status: in_progress
deps: [pid-xefg, pid-40lr]
links: [pid-gbuu]
created: 2026-12-13T03:26:17Z
type: feature
priority: 2
external-ref: gh-113
parent: pid-2jly
tags: [phase-7, ux, security, conversation-and-approvals]
---
# Opening a pull request shows about six network cards

open_pull_request declares no net capability (declared requests are exact paths), so the user sees one grant card per GitHub path unless they allow the whole site. Find a way to collapse them into one card, as web_fetch does. Also verify the compare request (compare/main...<base>) against the current GitHub REST docs (docs.github.com was unreachable; I3 fix). Known limit in docs/release/known-limits.md.


## Notes

**2026-12-26T08:20:38Z**

2026-12-26: plan with pid-gbuu. The architect's view there: once pull requests are a github tool with explicit repository, head and base, opening one is one request and so one card; the push keeps its own cards. This ticket's text describes the removed open_pull_request tool and needs updating when the work starts. One card for push and pull request together is out of scope (it would change the approval core).

**2026-12-26T08:47:45Z**

Owner, 2026-12-26: docs/release/known-limits.md now lists only major or surprising limits. The several network cards entry was removed from it; this ticket is the record.
