---
id: pid-2owt
status: open
deps: []
links: []
created: 2026-11-28T11:02:53Z
type: chore
priority: 4
tags: [owner, upstream, a2ui]
---
# Report upstream: @a2ui/web_core accepts {path} data bindings

The v1.0 `DataBindingSchema` in `@a2ui/web_core` accepts `{"path": ...}` as well as `{"@path": ...}`. The v1.0 spec and `a2ui_core` reject the former, so the schemas disagree.

- Found during plan 1d's upstream cross-check (docs/superpowers/plans/2026-11-28-pidroid-v2-phase1d-rulings.md); recorded in the post-v1 backlog on 2026-11-28 as an upstream report the owner may file.
- Done when the owner has filed it (or declined).
