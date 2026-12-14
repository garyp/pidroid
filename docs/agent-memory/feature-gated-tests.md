---
name: Feature-gated tests
description: Default test runs skip tests behind Cargo features; grep for them when changing shared types
last-checked: 2026-12-14
---

Some tests are behind Cargo features, and a default `cargo nextest` run skips them. When you change a shared
struct, grep for every test that builds or checks it, e.g. `cold_build_of_the_real_base_then_hit`, which a field
change broke while the default run passed.
