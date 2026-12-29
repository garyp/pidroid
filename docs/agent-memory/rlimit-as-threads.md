---
name: Threads under RLIMIT_AS
description: under an address-space cap, malloc arenas (64 MiB each) eat the cap and later thread spawns fail with EAGAIN; start threads first
last-checked: 2026-12-23
---

- glibc reserves up to 64 MiB of address space for each malloc arena, and makes a new arena when threads contend on
  malloc. Under `RLIMIT_AS` (the converter child's cap), a few threads that allocate can use up the cap that way.
  A thread started afterwards fails with `Resource temporarily unavailable (os error 11)`, and a fallible
  allocation (`read_to_end`, `try_reserve`) fails with an out-of-memory error, though resident memory is small.
- It varies with timing and core count, so one host can pass every time and a 2-vCPU runner can fail now and then.
  To confirm, run the child with `MALLOC_ARENA_MAX=1`: if the failure goes away, it was arenas.
- So a capped process creates its threads (rayon's pool, a Tokio runtime) before the work starts, and aborts if they
  cannot be created, and a fallible allocation that runs out aborts too: out of memory then reads as a kill. See
  `core/convert/src/bundle.rs` (`init_threads`) and `Tree::from_tar` in `core/bundle/src/lib.rs`.
- The child clears its environment (`env_clear`), and the result can differ with it: try by hand under `env -i`.
- To try the child by hand: `env -i RAYON_NUM_THREADS=4 prlimit --as=$((MB<<20)) core/target/debug/pidroid-convert
  bundle 33554432 0 < tree.tar`. Build the binary with `cargo build -p pidroid-core --features test-hooks,convert-child
  --bin pidroid-convert`, and the tar with `tar --format=gnu -C runtime-js/dist/base -cf tree.tar src node_modules
  build-config.json` (paths starting `./` are refused).
