---
id: pid-38ta
status: in_progress
deps: []
links: [pid-c1au]
created: 2026-12-29T15:05:10Z
type: bug
priority: 2
tags: [a2ui, ui, core, release-2-6]
---
# A Home pin shows "can't be shown" after a render_ui update leaves a component unreferenced

render_ui accepts an update that drops a component from a tree (upstream allows orphans; RendererState.markChecked), and the chat renders it (wire config, allowOrphanComponents). SurfaceStore::apply_messages (core/pidroid-core/src/surfaces.rs) upserts by id and checks only validate_components, so it stores the orphan; Home renders a stored surface with ValidationConfig.strict (ui/lib/home/surface_view.dart) and shows "This surface can't be shown." (INTEGRITY_ERROR: Component 'b' is not reachable from 'root'). Pinning such a surface from the chat stores the orphan too. Reproduce: root = Column([a, b]), update root = Column([a]), with the surface pinned. The a2ui skill (skill-body.md) tells the model not to drop components; revisit that sentence when fixed. Found reviewing PR 386.

## Acceptance Criteria

A pinned surface still renders after an update that leaves a component unreferenced.


## Notes

**2026-12-29T17:08:17Z**

2026-12-29, product rank: stays P2, in 2.6.0. A pinned card that stops showing on Home is visible to the user and the assistant can cause it with an ordinary update.
