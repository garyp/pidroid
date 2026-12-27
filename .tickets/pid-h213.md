---
id: pid-h213
status: open
deps: []
links: []
created: 2026-12-27T15:58:16Z
type: bug
priority: 2
tags: [core, release-2-4]
---
# Collect garbage before the cap in the codemode VM too

core/codemode/src/alloc.rs caps the script VM's heap like the runtime's allocator, never lowers the collection threshold and never runs the collector, so cyclic garbage can end a long script with out of memory while little is live. Port what core/runtime/src/runtime/quickjs.rs does (CappedAllocator::collect_before_cap, Engine::heap_at_cap), or correct the alloc.rs header, which says the two are changed together. See pid-jm8t.

