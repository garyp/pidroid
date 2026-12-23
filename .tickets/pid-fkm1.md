---
id: pid-fkm1
status: open
deps: []
links: [pid-6s5g]
created: 2026-12-23T23:28:36Z
type: feature
priority: 3
tags: [a2ui, ui, runtime-js, ux]
---
# Draw A2UI surfaces live while the model writes them

render_ui checks the whole block after the model finishes (upstream's non-streaming path). @a2ui/agent has a streaming parser (README "Streaming": openStream/feed/close, StreamedAnswer) and SurfaceView already takes appended messages. To settle: whether Pi Durable exposes partial tool arguments; a later block failing after parts are on screen; no actions before the surface is complete. Include loading placeholders with a2ui_flutter's A2uiFallbacks (from pid-6s5g).

