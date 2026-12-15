---
name: Cloud session disk space
description: The debug build fills the disk; what to delete and how to resume test.sh when it does
last-checked: 2026-12-14
---

- `core/target/debug` grows to about 22 GB, and the session's disk allowance is tight. Build with
  `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_INCREMENTAL=0` to keep it smaller.
- Safe to delete when space runs out (all rebuildable): `core/target/debug`, `core/target/x86_64-linux-android`,
  `ui/android/app/build`, `ui/build`. Don't delete `core/target/release` or anything else.
- `scripts/test.sh` refuses to start with under 25 GB free (`PIDROID_MIN_FREE_GB`). When the disk fills during a run,
  free space, then resume with `scripts/test.sh --from <section>` (sections are listed by `--help`). After deleting
  `core/target/debug`, start `--from` a section before the one that failed, not `cleanup`: its `cargo nextest list`
  rebuilds every deleted test binary.
