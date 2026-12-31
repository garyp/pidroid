---
name: rustfmt and frb_hidden modules
description: cargo fmt skips pidroid-core modules declared inside frb_hidden!; format with scripts/format.sh
last-checked: 2026-12-31
---

- `pidroid-core` declares most of its modules (`jsbuild`, `ui`, ...) inside `frb_hidden! { ... }` in `lib.rs` and
  `ui/mod.rs`. `cargo fmt` does not see modules declared inside a macro, so `cargo fmt --all --check` passes while
  `scripts/test.sh`'s format section (which runs `rustfmt --check --edition 2021` on each hidden module file) fails.
- To format: `scripts/format.sh` (`scripts/format.sh --check` to check only). It covers the workspace, these
  modules and the Dart files; `rust` or `dart` limits it to one. Tell implementer subagents to run it too.
