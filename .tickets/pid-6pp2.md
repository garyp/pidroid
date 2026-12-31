---
id: pid-6pp2
status: in_progress
deps: []
links: []
created: 2026-12-31T05:34:50Z
type: bug
priority: 2
parent: pid-8far
tags: [core, review, release-2-7]
---
# Converter lock layout: reusing a placed package can still give a second copy of its peer

core/convert/src/resolve/lock.rs, Layout::place: when the dependent's lookup finds an already placed copy with the same package id, it is reused without checking that each peer resolves from that copy's place to the one the dependent sees. Layout::holder checks this only for a new placement, so a reused copy can see a second instance of a peer (instanceof and singleton state then differ). Source: re-review of the on-phone resolver (pid-vdfw).

## Acceptance Criteria

A converter test where a reused copy sees a different peer instance than its dependent passes with one copy.

