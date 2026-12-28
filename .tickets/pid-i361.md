---
id: pid-i361
status: open
deps: []
links: [pid-6bon]
created: 2026-12-28T18:17:30Z
type: bug
priority: 3
parent: pid-brni
tags: [core, release-2-5]
---
# Treat a 2.4.0 manifest template with a 'card' argument as old-style, not damaged

A 2.4.0 extension whose pidroid.capabilities template has a placeholder path and an argument named `card` fails to parse even as an installed version (core/pidroid-core/src/ext/manifest.rs, the placeholder-path check in the template validation, which parse_installed_manifest runs too). It is treated as damaged instead of old-style, so the assistant cannot copy it with edit_extension to fix it. Rare: no built-in or known extension has one. Fix: refuse it in refuse_old_style like always_ask, so installed versions still read. From the architect's review of PR 355 (follow-up 4).

## Acceptance Criteria

Such an installed version reads, is turned off with the old-style notice and can be copied; a new proposal is still refused.

