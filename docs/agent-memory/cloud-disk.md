---
name: Cloud session disk space
description: The debug build fills the disk; what to delete and how to run test.sh when it does
last-checked: 2026-12-14
---

- `core/target/debug` grows to about 22 GB, and the session's disk allowance is tight. Build with
  `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_INCREMENTAL=0` to keep it smaller.
- Safe to delete when space runs out (all rebuildable): `core/target/debug`, `core/target/x86_64-linux-android`,
  `ui/android/app/build`, `ui/build`. Don't delete `core/target/release` or anything else.
- When the disk fills during `scripts/test.sh`, run it in pieces: copy the script to the scratchpad, cut it at a
  step boundary, and fix its `ROOT`, which it derives from its own path. After deleting `core/target/debug`, rebuild
  the codemode and test-hooks runtimes before the remote pass, which needs the `pidroid-runtime` binary.
