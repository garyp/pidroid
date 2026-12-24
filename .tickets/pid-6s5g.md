---
id: pid-6s5g
status: closed
deps: []
links: [pid-fkm1]
created: 2026-12-23T16:14:16Z
type: feature
priority: 3
tags: [a2ui, ui, ux]
---
# Show A2UI placeholders for components that cannot render (A2uiFallbacks)

a2ui_flutter 0.7.0 and later have A2uiFallbacks for pending, unknown and cyclic components (in the tree since #164). See whether it beats PiDroid's whole-surface 'can't be shown' (ui/lib/home/surface_view.dart).


## Notes

**2026-12-23T23:04:39Z**

2026-12-23: probed. An unknown component type or a self-reference fails catalog/graph validation, so SurfaceView shows the whole surface as "This surface can't be shown." and A2uiFallbacks.error is never reached. Only a reference to a component that never arrives renders blank (A2uiFallbacks.pending). Waiting for the owner's choice.

**2026-12-23T23:28:36Z**

2026-12-23: closed without the work, owner's call: surfaces arrive whole, so there is nothing for a placeholder to cover. Folded into pid-fkm1.
