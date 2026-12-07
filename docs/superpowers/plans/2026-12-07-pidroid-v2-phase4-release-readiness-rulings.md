# PiDroid v2 Phase 4: rulings

Plan: [`2026-12-07-pidroid-v2-phase4-release-readiness.md`](2026-12-07-pidroid-v2-phase4-release-readiness.md). Spec:
[`2026-12-07-pidroid-v2-phase4-release-readiness-design.md`](../specs/2026-12-07-pidroid-v2-phase4-release-readiness-design.md).

## Milestone 1 (after Task 7)

Run 2026-12-07 at ca6ad32 (Task 7's feature commit a16cfe0, plus the CLI fix below).

- **`scripts/test.sh`:** PASS in 17m56s (1,076 s), with the Flutter and Android steps (PATH and `ANDROID_HOME`
  exported). runtime-js 303 pass; `cargo fmt` clean; cargo deny and npm audit clean; core without test hooks 1/1 and
  207/207; workspace with test hooks 1685 passed, 3 skipped; Flutter format and analyze clean, 416 tests passed; frb
  and Pigeon output fresh; Android unit tests and both x86_64 APKs BUILD SUCCESSFUL; the symbol and strip checks
  passed, including Task 7's new `libpidroid_runtime.so` checks (the release library exports
  `Java_app_pidroid_runtime_RuntimeNative_serve`; neither runtime library holds `pidroid_core::` or
  `pidroid-core/src/`; `libpidroid_core.so` exports no `Java_app_pidroid_runtime_`; the release library is stripped;
  neither holds a hostile-mode case name or `serve_hostile`).
- **Emulator `all`** (run.cloud API 36, `sdk_gphone64_x86_64`, emulator `9d9a7b13`): `SELFTEST DONE passed=46
  failed=0 expected=46` in 3m49s including the build. `ext_tests_in_sandbox`: `ext_tests_ms=770 passed=2 failed=0`,
  child pid 7547 (app 7291). `runtime_child_isolated`: isolated uid 99018, its own pid, data dir `ENOENT`.
- **Emulator `ui`** (emulator `4c4f349c`): `SELFTEST DONE passed=37 failed=0 expected=37` in 14m23s including the
  build, all 19 drives OK. Task 6's interim approval-card state (site buttons without Rust's `site_label` /
  `domain_label`, Task 8) did not trip it.
- Every emulator started was deleted (`runcloud android list --json` is `[]`).

### Failures found and fixed

1. **`pidroid-cli` did not compile** under `scripts/test.sh` (product, fixed in ca6ad32): 37426fc (Task 6) gave
   `Params::Mcp` an `args_text` field, and the CLI's `params_json` pattern did not name it. It now ignores it
   (`Params::Mcp { args, .. }`); the JSON is unchanged. No earlier task built the whole workspace.

### Task 7 decisions

1. **Instance name `sandbox_<n>`, not `sandbox-<n>`.** Question: the brief names `sandbox-<n>`, but
   `bindIsolatedService` refuses it: AOSP `ActivityManagerService` checks `instanceName.matches("[a-zA-Z0-9_.]+")`
   and throws `Illegal instanceName` (frameworks/base `services/core/java/com/android/server/am/
   ActivityManagerService.java`, main, L13754–13757). Ruling: `sandbox_<n>`.
2. **`runtime_child_isolated` accepts `EACCES` or `ENOENT`.** Question: the brief expects `EACCES` on the app's data
   dir, but on API 36 an isolated process cannot see that path at all (app data isolation), so `open(2)` fails
   `ENOENT`, as codemode's child's does (phase 2c, `codemode_child_isolated`). The app itself lists the dir in the
   same test, so `ENOENT` is a refusal, not a wrong path. Ruling: the test passes on `EACCES` or `ENOENT` and fails on
   anything else, an open included.
3. **The spawn is under the job's wall** (Task 5 review carry a): `ProcessSandbox::run` sets one deadline at the
   start and puts both the spawn (Android's bind) and the run under it. A child handed back after the wall is dropped
   with the abandoned blocking task's output, which kills it. Desktop test `sandbox_process::spawn_under_wall`.
4. **`IRuntime.serve` kinds:** 0 is a sandbox job; any other kind makes the child exit at once (the agent's runtime
   is Task 10).
