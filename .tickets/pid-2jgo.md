---
id: pid-2jgo
status: open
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

