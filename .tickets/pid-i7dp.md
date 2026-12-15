---
id: pid-i7dp
status: open
deps: [pid-ba05]
links: [pid-ejl9]
created: 2026-12-14T21:52:25Z
type: chore
priority: 4
tags: [core, runtime-js, review]
---
# Tighten the runtime's minimal WritableStream/TransformStream

core/runtime/src/shims/globals.js gained minimal WritableStream, TransformStream and pipeThrough for CompressionStream (Phase 7b). Known deviations from the Streams spec, harmless for current callers: abort() during a pending close ends in state closed; a released writer can still write; pipeThrough ignores options; no pipeTo; no backpressure; after a readable cancel a later write recreates a native codec (bounded by the 64-codec cap). Revisit when pid-ejl9 (Blob) makes native deflate live or a bundled library starts using these. Source: Phase 7b Task 6 review and re-review (2026-12-14).

