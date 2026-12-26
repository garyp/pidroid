---
name: Cloud session disk space
description: The debug build fills the disk; what to delete and how to resume test.sh when it does
last-checked: 2026-12-26
---

- `core/target/debug` grows to about 22 GB, and the session's disk allowance is tight. Build with
  `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_INCREMENTAL=0` to keep it smaller, focused runs too: a `--lib` run of
  `pidroid-core` with the default debug info passed 9 GB before it linked; with both set, that run plus five
  test-hooks integration binaries and clippy came to about 5 GB (2026-12-16).
- Safe to delete when space runs out (all rebuildable): `core/target/debug`, `core/target/x86_64-linux-android`,
  `ui/android/app/build`, `ui/build`. Don't delete `core/target/release` or anything else.
- `scripts/test.sh` refuses to start with under 25 GB free (`PIDROID_MIN_FREE_GB`). When the disk fills during a run,
  free space, then resume with `scripts/test.sh --from <section>` (sections are listed by `--help`). After deleting
  `core/target/debug`, start `--from` a section before the one that failed, not `cleanup`: its `cargo nextest list`
  rebuilds every deleted test binary.
- Rerun a single test with test.sh's own settings (`CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`, and the same
  `--workspace --features pidroid-core/test-hooks`, filtered with `-E 'test(<name>)'`). Different settings or a
  per-package `-p` build start a second full build beside the first and fill the disk (a plain
  `cargo test -p pidroid-core --lib` after a test.sh run does this; with 5 GB free it ran out, 2026-12-19).
- `CARGO_PROFILE_DEV_STRIP=symbols` cuts the test-hooks build to about 13 GB; `scripts/test.sh` sets it by default.
  Unstripped, the build reached 21 GB and filled a disk with 21 GB free (2026-12-15).
- The UI and Android sections (`--from ui`) don't use `core/target/debug`: delete it first and run them with a lower
  `PIDROID_MIN_FREE_GB` (12 was enough, 2026-12-15).
- A failing nextest run in the `workspace` section ends the section before the `pidroid-bundle --features build`
  and doctest steps: run those two by hand after fixing (2026-12-16). With ~16 GB free the test-hooks debug build plus
  the `remote` pass fills the disk: delete `core/target/debug` before `--from ui`, and the `cleanup` section (needs a
  rebuild for `cargo nextest list`) is skipped.
- Don't share one `CARGO_TARGET_DIR` between worktrees of the repository: workspace crates get the same file names in
  each, so one tree's build overwrites the other's test binaries, and a run tests the other branch's code. Give each
  worktree its own target with `CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_STRIP=symbols`
  (2026-12-26).
- A `core/target` moved from another worktree fails to build: its build scripts keep that worktree's absolute paths
  (`read .../schema/capabilities.schema.json: No such file or directory`). Delete `core/target/debug` and
  `core/target/x86_64-linux-android` and `core/target/release` rather than moving them (2026-12-26).
