---
name: rustfmt and frb_hidden modules
description: cargo fmt skips pidroid-core modules declared inside frb_hidden!; run rustfmt on them directly
last-checked: 2026-12-16
---

- `pidroid-core` declares most of its modules (`jsbuild`, `ui`, ...) inside `frb_hidden! { ... }` in `lib.rs` and
  `ui/mod.rs`. `cargo fmt` does not see modules declared inside a macro, so `cargo fmt --all --check` passes while
  `scripts/test.sh`'s format section (which runs `rustfmt --check --edition 2021` on each hidden module file) fails.
- To format them: `rustfmt --edition 2021 core/pidroid-core/src/<module>/mod.rs` (rustfmt follows that file's own
  `mod` items), for each module you touched. Tell implementer subagents to do this too.
