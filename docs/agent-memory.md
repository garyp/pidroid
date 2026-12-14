# Agent memory

What agents working on PiDroid have learned on their own: environment quirks, test lessons and working habits. The
owner's guidance is in `CLAUDE.md`; this file is secondary to it. See "Agent memory" in `CLAUDE.md` for how to keep
this file.

Each entry ends with the date it was last checked. Recheck an entry before relying on it when it matters, and fix or
delete it when it is wrong.

## Cloud sessions

- Disk is the scarce resource. `core/target/debug` grows to about 22 GB. Build with `CARGO_PROFILE_DEV_DEBUG=0` and
  `CARGO_INCREMENTAL=0` to keep it smaller. (2026-12-14)
- Safe to delete when space runs out (all rebuildable): `core/target/debug`, `core/target/x86_64-linux-android`,
  `ui/android/app/build`, `ui/build`. Don't delete `core/target/release` or anything else. (2026-12-14)
- When the disk fills during `scripts/test.sh`, run it in pieces: copy the script to the scratchpad, cut it at a
  step boundary, and fix its `ROOT`, which it derives from its own path. After deleting `core/target/debug`,
  rebuild the codemode and test-hooks runtimes before the remote pass, which needs the `pidroid-runtime` binary.
  (2026-12-14)
- The runcloud CLI lives in `~/.cache/pidroid-runcloud`. After emulator work, stop every emulator you started and
  check that `~/.cache/pidroid-runcloud/node_modules/.bin/runcloud android list --json` prints `[]`. (2026-12-14)
- GitHub: only `gh api` REST works (GraphQL and `gh pr` are refused). The proxy blocks tag pushes. (2026-12-14)

## Tests

- A test that times something must warm lazy globals before starting the clock. The first
  `jsbuild::derived::current()` (the `DerivedRegistry`) takes about a second; see `ext_tests`'
  `slow_transpile_is_converter_failed`. (2026-12-14)
- Tests that are slow under load get their own CPU budget (`threads-required`) in `core/.config/nextest.toml`.
  Check that load really is the cause before adding one. (2026-12-14)
- Some tests are behind Cargo features and default runs skip them. When you change a shared struct, grep for every
  test that builds it, e.g. `cold_build_of_the_real_base_then_hit`. (2026-12-14)
- The release check's bundle-leak patterns are 64-byte windows of the base archive. A window of low-information
  bytes (a table the core library also holds) gives a false positive; `scripts/base-archive.mjs` `windows()` picks
  high-information windows. (2026-12-14)

## Working habits

- Commit by explicit path, never `git add -A`. Never stage `runtime-js/dist` (build output). (2026-12-14)
- Never `dart format` generated code (`*.g.dart`, `ui/lib/src/rust`). (2026-12-14)
- No sed or regex mass deletions on source; edit with exact replacements. (2026-12-14)
- Parallel subagents in one checkout need disjoint file lists. When a stop hook asks for a commit while subagents
  are still editing, don't commit their files. (2026-12-14)
- Signing: throwaway signing keys are for emulators only; never install a throwaway-signed `app.pidroid` on a phone.
  The release key never enters the repo or a cloud session. (2026-12-14)
- Nothing from Anytype (the owner's fork, its APKs or client library) is committed. (2026-12-14)
