---
name: Timing tests and load
description: Warm lazy globals before a clock starts; wait for events with gate.rs, not sleeps; give load-sensitive tests their own CPU budget
last-checked: 2026-12-31
---

- A test that times something must warm lazy globals before starting the clock. In a test build, the first
  `jsbuild::derived::current()` before any boot reads the prefilled cache entry, or, with a missing or stale one,
  builds, compiles and describes the base (several seconds); see `slow_transpile_is_converter_failed` in
  `core/pidroid-core/tests/ext_tests.rs`.
- A booting test slows down without failing when a hot crate is unoptimised in the dev profile (`core/Cargo.toml`):
  a dependency can switch flate2's backend. Profile one test with `perf` and read the symbols' crates.
- Per-process test memos (`jsbuild::test_support`'s `OnceLock`s) don't help across tests: nextest runs each test in a
  process of its own, so a memo a typical test reaches costs every test. Profile a slow test with `perf`
  (`apt-get install linux-tools-generic`, then `/usr/lib/linux-tools/*/perf record -g` on the integration binary
  built with `CARGO_PROFILE_DEV_STRIP=none`).
- Tests with tight time bounds get `threads-required = "num-cpus"` in `core/.config/nextest.toml`. Check that load
  really is the cause before adding one: a timing failure was once blamed on load when the clock was the problem.
- A test that sleeps and then expects an event is a load flake; wait for the event. `core/pidroid-core/tests/common/gate.rs`
  has `Gate` (a host function that parks JS until the test releases it and says when JS has reached it) and
  `eventually` (retry a probe, such as a call that reports a limit trip, until it gives a result). Tests built on them
  need no `timing` group or `threads-required` entry in `core/.config/nextest.toml` (`runtime_basic` left it this way).
  For child processes, order the steps with pipes from `pre_exec` (`datadir::tests::reopen_while_a_forked_child_holds_the_lock_fd`).
- For `CpuBudgetExceeded` in a test, log each slice's thread CPU (temporarily, in `SliceClock`, `core/runtime`) with the
  host call whose reply started it. A loop whose `await`s all resolve at once (parsing what has already arrived) is one
  slice: only a host reply or a timer starts another. Busy processes beside the test did not lengthen a slice much
  (2026-12-31), so a slice near its limit on an idle machine is the thing to fix.
