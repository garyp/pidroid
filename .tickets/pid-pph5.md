---
id: pid-pph5
status: open
deps: []
links: []
created: 2026-11-27T07:53:19Z
type: feature
priority: 3
tags: [ui, owner]
---
# Direct media links in surfaces

Load images, video and audio in surfaces directly instead of sending every file through Rust.

- The owner asked to discuss it later (plan 1d, docs/superpowers/plans/2026-11-27-pidroid-v2-phase1d-builtins.md), and it went on the post-v1 list on 2026-11-28. Needs a design discussion first; it interacts with the egress and permission model, since Rust is where media access is gated today.
