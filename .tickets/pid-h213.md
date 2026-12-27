---
id: pid-h213
status: closed
deps: []
links: []
created: 2026-12-27T15:58:16Z
type: bug
priority: 2
tags: [core, release-2-5]
---
# Collect garbage before the cap in the codemode VM too

core/codemode/src/alloc.rs caps the script VM's heap like the runtime's allocator, never lowers the collection threshold and never runs the collector, so cyclic garbage can end a long script with out of memory while little is live. Port what core/runtime/src/runtime/quickjs.rs does (CappedAllocator::collect_before_cap, Engine::heap_at_cap), or correct the alloc.rs header, which says the two are changed together. See pid-jm8t.


## Notes

**2026-12-27T19:03:26Z**

Product, 2026-12-27: moved to 2.5.0. It would mean new code and retesting on the 2.4.0 release commit, and the failure is a script ending with an error, with no data lost. Stays P2.

**2026-12-27T19:45:51Z**

Fixed by porting CappedAllocator::collect_before_cap to core/codemode/src/alloc.rs (test cyclic_garbage_is_collected_before_the_cap). heap_at_cap has no counterpart to port: the VM has no heap check between commands. A single allocation larger than the room left is still refused, as in the runtime.
