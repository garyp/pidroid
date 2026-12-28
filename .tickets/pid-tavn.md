---
id: pid-tavn
status: in_progress
deps: []
links: []
created: 2026-12-28T11:57:02Z
type: task
priority: 1
tags: [docs, release-2-5]
---
# Write the architecture commitments on one page and design against it

2.4.0 retrospective, asked for by the owner (2026-12-28): find why there were so many architecture misses and why review did not flag them. The misses: extension-named permissions outside the path model, a built-in-only manifest key (askerName), a second waiting-on-the-user pipeline beside approvals (project files, architecture/2.4.0-owner-questions-answers.md; fixes are pid-50fs, pid-oto7, pid-i732, pid-fixt).

Causes found in the thread record:
- The path model (Phase 6 permissions design, "Decided with the owner" items 3 to 5) is written only in that spec. Neither CLAUDE.md, the owner decisions doc nor the architect's own rules doc of 2026-12-24 mentions it, and that rules doc (https://claude.ai/artifact/U6mqYnWPnELwqC5fHa9Vb6) proposed docs/architecture.md, which was never added.
- The architect itself proposed the extension-named key (architecture/git-push-check-in-core.md, 2026-12-27) and the user-job lease, so the design started outside the model and nobody checked the architect's proposals.

Add docs/architecture.md (short): Rust is the boundary; every permission is a path with read/write/call; one mechanism for one need; extensions use only public APIs, with no key or API only a built-in may use; lean core. Start from the rules doc. Point to it from CLAUDE.md. A design that adds a core mechanism, public extension API, manifest key or permission or stored shape says which of these apply and names the nearest existing mechanism and why it is not reused. This applies to the architect's own proposals too.

## Acceptance Criteria

docs/architecture.md exists, CLAUDE.md points to it, and the Software architect thread has been told to design and review against it.

## Notes

**2026-12-28T12:00:42Z**

Product, 2026-12-28: P1, first of the retrospective's tickets, and before the design of pid-50fs starts, so that design is the first one checked against the page.
