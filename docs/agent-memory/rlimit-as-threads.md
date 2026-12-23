---
name: Threads under RLIMIT_AS
description: under an address-space cap, malloc arenas (64 MiB each) eat the cap and later thread spawns fail with EAGAIN; start threads first
last-checked: 2026-12-23
---

- glibc reserves 64 MiB of address space for each malloc arena, and makes a new arena when threads contend on
  malloc. Under `RLIMIT_AS` (the converter child's cap), a few busy threads can use up the cap that way. A thread
  started afterwards fails with `Resource temporarily unavailable (os error 11)`, though resident memory is small.
- It varies with timing and core count, so one host can pass every time and a 2-vCPU runner can fail now and then.
  To confirm, run the child with `MALLOC_ARENA_MAX=1`: if the failure goes away, it was arenas.
- So a capped process creates its threads (rayon's pool, a Tokio runtime) before the work starts, and aborts if they
  cannot be created: out of memory then reads as a kill. See `core/convert/src/bundle.rs` (`init_threads`).
- To try the child by hand: `prlimit --as=$((MB<<20)) core/target/debug/pidroid-convert bundle 33554432 < tree.tar`,
  where the binary comes from `cargo build -p pidroid-core --features test-hooks,convert-child --bin pidroid-convert`
  and a GNU tar of `runtime-js/dist/base` serves as `tree.tar`.
