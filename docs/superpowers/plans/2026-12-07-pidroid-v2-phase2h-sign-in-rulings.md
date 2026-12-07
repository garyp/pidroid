# PiDroid v2 phase 2h: rulings

## Pre-flight rulings (2026-12-07)

The controller accepted every ruling of the pre-flight scan
(`.superpowers/sdd/2026-12-07-pidroid-v2-phase2h-sign-in/preflight.md`), F1–F19, with F3 refined: the refresh is
spawned on the core runtime's handle, and `refresh_survives_agent_close` (Task 7) checks it. Each ruling is written
into the plan task it affects. Owner-visible ones are plan Decisions 5 (F4: the debug APK binds 1455), 15 (F19:
audit outcome `started`), 18 (F10: Copy additions `the network failed` and `too many requests reached the sign-in`),
19 (F16: the replace dialog on an API-key save while signed in) and 20 (F19: a restore regenerates `install_id`;
spec C17 corrected).

## Milestone (after Task 11)

Run 2026-12-07 (plan Task 12). J42 at 7d597fe; the drive fixes at 172b0f7.

- **`scripts/test.sh`:** PASS at c50fe1c in 18m24s (05:31–05:50 UTC), with the Flutter and Android steps (PATH and
  `ANDROID_HOME` exported). runtime-js 299 pass; `cargo fmt` clean; core without test hooks 200/200; workspace with
  test hooks 1574 passed, 3 skipped; doctests ok; Flutter format and analyze clean, 411 tests passed; frb and Pigeon
  output fresh; Android unit tests and both x86_64 APKs BUILD SUCCESSFUL; the symbol and strip checks passed. The
  generated `lib/src/host_api.g.dart` did not matter: the format step skips `*.g.dart`, and the Pigeon freshness
  check passed, so it was left as Pigeon writes it.
- **Emulator `ui`** (run.cloud API 36, `sdk_gphone64_x86_64`): `SELFTEST DONE passed=50 failed=0 expected=50` in
  15m15s (06:28–06:43 UTC), all 19 drives OK. J1 (`set_key_boots`), J22 (`model_picker_reaches_model`,
  `model_unavailable_requires_pick`, `settings_default_model`), J37–J41 and J42 (`sign_in_openrouter`, 68.1 s)
  passed, then `budget_counts_requests` and `export_restore` on J41's providers.
- **Emulator `lifecycle`:** `SELFTEST DONE passed=9 failed=0 expected=9` in 3m56s (06:43–06:47 UTC); the Task 10
  self-test `signInService` ran on a device for the first time and passed.
- **Browser:** `com.android.chrome` 133.0.6943.137 (App info on a fresh run.cloud emulator), the Custom Tabs
  provider. No Chrome first-run screen blocked the Custom Tab.
- **`bootMs`** (suite `perf`, median of 5 cold starts of this build's debug APK, run.cloud API 36, 06:47–06:50 UTC;
  a record only, Decision 17):

  | Measure | Median (ms) | Max (ms) | 2g phase end |
  |---|---|---|---|
  | `boot_bytecode` | 756.3 | 800.0 | 749.5 |
  | `boot_bytecode_preinstalled` | 394.0 | 398.2 | 397.4 |
  | `boot_source` | 949.3 | 1177.4 | 917.0 |

### Failures found and fixed

1. **`pidroid-cli` did not compile** under `scripts/test.sh` (product, fixed in c50fe1c): Task 2 made
   `SecretStore::list` return `CredentialState`, and `secrets list` still passed it where `CredentialKind` was
   expected. It now passes `state.kind`; its JSON is unchanged (`approvals_cli.rs`, `cli.rs` pass). No earlier task
   built the whole workspace.
2. **Disk full** in the second `scripts/test.sh` run (the test-hooks link step). 107 superseded test executables in
   `core/target/debug/deps` (older hashes of the same test name) were deleted, 5.9 GB; nothing else.
3. **J42's drive could not tap the browser's links** (run 1, DRIVE 17 `no node "PiDroid is signed in…"`): the tap on
   `Allow` landed at (33, 345) px. Chrome reports a web node's bounds in CSS pixels offset from the web view's corner
   (the accessibility dump: `web-view "Mock OpenRouter" @ 0,279 1082x2058`, `other "Allow" @ 8,334 51x22`, its
   paragraph at y 296 = 279 + the page's 16 px margin). **Ruling:** J42 reaches the page's links with the drive's
   `press` (Tab to the node, then Enter), which needs no coordinates; the app is unchanged (172b0f7).
4. **The "J9 `plan.txt` picker flake" is a drive bug** (runs 2 and 3 stopped at DRIVE 14 `"plan.txt" still shows
   after 3 taps`; the re-run once, unchanged, failed the same way). The script took the display size from the tree's
   `screen` 3 s after the launch, and that read `1337x2400` on a `1080x2400` emulator (a probe read 1080, 1337, 1151,
   then 1080 again over 8 s while the app window's root stayed `1080x2400`). Every drive tap then landed at 0.81 of
   its x: `Show roots` at 0.055 instead of 0.068 (still on the button), `plan.txt` at 0.5565 instead of 0.6889
   (between the picker's columns). Plans 2f and 2g saw the same 0.055 on every failing run. **Ruling:** the display
   size now comes from the app window's root bounds (172b0f7). The next run read `1080x2400` and J9 passed.

### Flakes

None left: the J9 failures above were the display-size bug.
