---
name: Timing tests and load
description: Warm lazy globals before a clock starts; wait for events with gate.rs, not sleeps; give load-sensitive tests their own CPU budget
last-checked: 2026-12-15
---

- A test that times something must warm lazy globals before starting the clock. The first
  `jsbuild::derived::current()` (the `DerivedRegistry`) takes about a second; see
  `slow_transpile_is_converter_failed` in `core/pidroid-core/tests/ext_tests.rs`.
- Tests with tight time bounds get `threads-required = "num-cpus"` in `core/.config/nextest.toml`. Check that load
  really is the cause before adding one: a timing failure was once blamed on load when the clock was the problem.
- A test that sleeps and then expects an event is a load flake; wait for the event. `core/pidroid-core/tests/common/gate.rs`
  has `Gate` (a host function that parks JS until the test releases it and says when JS has reached it) and
  `eventually` (retry a probe, such as a call that reports a limit trip, until it gives a result). Tests built on them
  need no `timing` group or `threads-required` entry in `core/.config/nextest.toml` (`runtime_basic` left it this way).
  For child processes, order the steps with pipes from `pre_exec` (`datadir::tests::reopen_while_a_forked_child_holds_the_lock_fd`).
