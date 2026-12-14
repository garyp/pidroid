---
name: Timing tests and load
description: Warm lazy globals before a clock starts; give load-sensitive tests their own CPU budget
last-checked: 2026-12-14
---

- A test that times something must warm lazy globals before starting the clock. The first
  `jsbuild::derived::current()` (the `DerivedRegistry`) takes about a second; see
  `slow_transpile_is_converter_failed` in `core/pidroid-core/tests/ext_tests.rs`.
- Tests with tight time bounds get `threads-required = "num-cpus"` in `core/.config/nextest.toml`. Check that load
  really is the cause before adding one: a timing failure was once blamed on load when the clock was the problem.
