---
id: pid-ujws
status: closed
deps: []
links: [pid-cuid, pid-bund]
created: 2026-12-15T00:29:08Z
type: bug
priority: 2
tags: [tests, core, flaky]
---
# bundle_killed_by_memory_cap_is_killed_not_refused fails on a 24-core host

core/pidroid-core/tests/bundle_op.rs:95 'a tiny tree builds under the tight cap' fails every time, alone or in the workspace pass, on a 24-core, 58 GB host: the JS build tool child panics in rayon-core registry.rs:171 (thread pool creation) under the cap (exit status 101). Likely rayon sizes its pool by core count and the cap's address-space limit cannot hold that many thread stacks; not confirmed. Found 2026-12-15 running scripts/test.sh for pid-3kox. Idea: set RAYON_NUM_THREADS for the build child under the cap.

## Acceptance Criteria

The test passes on a host with 24+ cores.


## Notes

**2026-12-15T02:34:31Z**

Cause confirmed: Rolldown's tokio runtime and rayon pool had a thread per core; their stacks and allocator arenas exceeded the 512 MiB RLIMIT_AS on a 24-core host. The build now uses 4 threads (pidroid_bundle::BUILD_THREADS; RAYON_NUM_THREADS for the child). Android's converter service does not set RAYON_NUM_THREADS.
