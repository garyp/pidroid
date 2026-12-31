---
id: pid-m75h
status: open
deps: [pid-u2z3, pid-vdfw, pid-1l8y, pid-c5au]
links: []
created: 2026-12-28T12:56:21Z
type: feature
priority: 2
parent: pid-8far
tags: [core, ui, owner-observations, release-2-7]
---
# Upgrade PiDroid's own npm packages from the phone

Packages section on the source card, reconcile on app update, storage copy before first start and restore on fallback, the list of extensions whose ranges no longer fit, and the lock written back for a pull request. Design: docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, section 6.

## Acceptance Criteria

A Pi Durable upgrade proposed on the phone applies, and a failed one falls back with no data lost.


## Notes

**2026-12-31T04:15:52Z**

Retagged from release-2-6 to release-2-7: extension packages don't depend on it, and it is the riskiest part (the storage copy and fallback).
