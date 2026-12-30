---
id: pid-x9mg
status: open
deps: []
links: []
created: 2026-12-30T04:35:56Z
type: feature
priority: 4
tags: [runtime-js, owner-observations]
---
# Intl in locales other than en-US

The runtime's Intl (runtime-js/src/intl-polyfill.ts) formats en-US only, whatever locale is asked for; also no zone abbreviations (a timeZoneName is an offset). Known gap accepted for 2.6.0 (product manager, 2026-12-30).

## Acceptance Criteria

Intl formats the locales it is asked for.

