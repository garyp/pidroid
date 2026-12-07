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

## Phase end (Task 14)

Run 2026-12-07 (plan Task 14) on run.cloud API 36 (`sdk_gphone64_x86_64`). Fixes at efa4761, e4429f6, a124454,
5fc1069 (product) and acf495d.

- **`scripts/test.sh`:** PASS at dbae0ff in 18m49s (07:12–07:31 UTC), with the Flutter and Android steps:
  runtime-js 299 pass; `cargo fmt` clean; core without test hooks 200/200; workspace with test hooks 1574 passed,
  3 skipped; doctests ok; Flutter format and analyze clean, 411 tests passed; frb and Pigeon output fresh; Android
  unit tests and both APKs BUILD SUCCESSFUL; the symbol and strip checks passed. `dist/agent/` 7,238,924 bytes in 35
  files (entry 4,149,943).
  After the MCP fix (5fc1069) it passed again at 8ebbd75 (its code is acf495d's; later commits are docs) in 19m49s
  (09:46–10:06 UTC): core without test hooks 201/201, workspace with test hooks 1575 passed, 3 skipped (the new
  `observer_finish_bumps_changes`), everything else as above.
- **Emulator `ui`:** `SELFTEST DONE passed=53 failed=0 expected=53` at acf495d (run 5; 09:07–09:37 UTC, 30m04s
  with the build and push, about 16 minutes on the device), all 23 drives OK. J1 (`set_key_boots`), J22
  (`model_picker_reaches_model`, `model_unavailable_requires_pick`, `settings_default_model`), J37–J41 and J42–J45
  (`sign_in_openrouter` 58.8 s, `sign_in_chatgpt` 48.9 s, `sign_in_expired_again` 76.7 s, `sign_out_both` 28.2 s)
  passed, then `budget_counts_requests` and `export_restore`.
- **Emulator `all`:** `SELFTEST DONE passed=45 failed=0 expected=45` at acf495d in 4m51s (09:38–09:43 UTC), both
  drives OK; `lifecycle/signInService` passed (103 ms).
- **Browser:** `com.android.chrome` 133.0.6943.137, the Custom Tabs provider (read at the milestone from App info on
  the same run.cloud image the same day; not read again). No Chrome first-run screen blocked the Custom Tab.
- **`bootMs`** (suite `perf`, median of 5 cold starts of this build's debug APK at acf495d, 09:43–09:46 UTC, 2m34s; a record
  only, Decision 17):

  | Measure | Median (ms) | Max (ms) | Milestone | 2g phase end |
  |---|---|---|---|---|
  | `boot_bytecode` | 756.1 | 765.6 | 756.3 | 749.5 |
  | `boot_bytecode_preinstalled` | 391.1 | 397.7 | 394.0 | 397.4 |
  | `boot_source` | 947.5 | 1040.6 | 949.3 | 917.0 |

### Failures found and fixed

1. **J44 left the required picker open** (`ui` run 1): `closeSheet` taps the barrier, but the required picker is not
   dismissible (`model_picker.dart` `_showSheet`: no barrier, no drag; its `Cancel` closes it). J44 timed out on
   `the sheet closed`, and J45 then could not open the drawer. Test fix: `cancelRequiredPicker` taps the sheet's
   `Cancel`, in J44 and J45 (efa4761). Before it, J44 had already passed the `sign_in_expired` text and the
   required picker's sign-in reason.
2. **J44 read OpenAI's status off screen** (run 2): Providers builds only the rows on screen, and OpenAI is below the
   first screenful. Test fix: J44 scrolls to the row first, as `openProvider` does (e4429f6).
3. **J45 looked for the drawer on Providers** (run 3): Providers shows Back, not the drawer. Test fix: one
   `settledBack` to Settings before the conversations (a124454).
4. **J45's second Send hit a snackbar** (run 4): the first conversation's `Cancel` leaves the refusal's snackbar
   over the composer, so the tap on Send in J43's conversation never reached it and no picker opened.
   `cancelRequiredPicker` now waits until the snackbar is gone (acf495d).
5. **J32 `mcp_server_add_and_call` showed `Connected · 0 tools` for 60 s** (runs 2 and 4; product, fixed in 5fc1069).
   `McpState::record_page_at` recorded the observed tools without bumping `changes()`, so when the runtime reported
   the server connected before egress reached the end of the `tools/list` answer, Settings never re-read the
   tools. The page now bumps the watch; `egress::mcp::tests::observer_finish_bumps_changes` fails without the fix.
   Present since plan 2e; the 2h build's timing made it show. MCP tests: 54/54 (`mcp_config`, `mcp_conformance`,
   `mcp_egress`, `mcp_http`).

### Flakes

None recorded: every failure above had a cause and a fix, and run 5 passed with all of them in.

## Rulings during the tasks

From the SDD ledger, in task order. Each names what it changed and its cost if wrong.

1. **Task 2: an `oauth` credential must match its binding's method.** `put_credential` and `replace_if` refuse a
   `Credential::Oauth` whose method differs from `binding.method` (fail closed at write), and
   `oauth_credential_not_usable` gets its own setup. The brief required the equality, and `CredentialState` cannot
   carry it. Cost if wrong: one extra refusal path.
2. **Task 4, departure (a): `ProviderError` and `TooManyRequests` take the shared claim,** so a matching `error=`
   after a claim answers 409. Spec C20's step order puts 409 before the error check. Cost if wrong: an error after a
   claim reads 409, not 400.
3. **Task 4, departure (b): request 33 after a claim answers 429 and does not end the listener;** the claim's owner
   ends it. Cost if wrong: the listener stays up until the claimed exchange ends.
4. **Task 4, fix round 1:** tests for both departures; a cap on concurrent connections (a hostile local app could
   otherwise exhaust the process's descriptors); `close()` awaits the accept task, so port 1455 is free when `ended`
   fires.
5. **Task 6: Copy additions** `Sign-in failed: the sign-in could not be stored`, and a failed port-0 bind reads
   `the network failed` (port 0 is desktop-test only). Owner-visible; cost if wrong: copy edits.
6. **Task 6: `store_sign_in` does not boot the agent while it is Paused** (it departs from `set_provider_key`), which
   avoids a reboot after shutdown. Cost if wrong: a sign-in made while paused needs a manual resume.
7. **Task 6, fix round 1: `start_sign_in` retries a busy fixed-port bind briefly.** The browser-delivered end
   publishes `Done` before the listener's close finishes, so a J43-style restart could otherwise flake.
8. **Task 7, departures 1 and 2:** `on_change` marks providers stale (no mid-run `setProviders`); an expired entry
   reaches egress with an empty value and is refused at substitution. Cost if wrong: none to security.
9. **Task 7, fix round 1:** the placeholder misuse checks run before the expired check and before `fresh_tokens`, so
   misuse is always audited and a refused request never triggers a refresh.
10. **Task 10: `SignInReturn.flags()` adds `FLAG_ACTIVITY_NEW_TASK`** to the plan's `CLEAR_TOP | SINGLE_TOP`, and
    the spec's Android host line says so. Without it, any app could put a second `MainActivity` and engine into its
    own task (task hijacking). Cost if wrong: none (with the default affinity it lands in PiDroid's own task).

11. **Final review I1 (controller ruling): a cancel during the exchange wins.** Amends spec step 5 and its Testing
    line. The exchange may finish, but nothing is stored, the sign-in ends `Cancelled` (or `Sign-in failed: no
    browser`), and the old credential stays; a new start and shutdown cancel the same way. A cancel that comes once
    the store has begun is too late and the sign-in ends `Done`. Test `cancel_during_exchange_stores_nothing`
    replaces `cancel_during_exchange_still_stores`. Why: the replace dialog promises the old credential goes only
    when sign-in succeeds, and an API key often cannot be shown again; UPCL L391's reason is about refresh, not a
    first exchange. Cost if wrong: a cancelled OpenRouter sign-in leaves an unused key on the account (spec Known
    gaps).

### Implementer calls for the owner (Task 6)

- A cancel that arrives while the token exchange runs ends the sign-in `Done`, not `Cancelled`. Superseded by
  ruling 11: it now ends `Cancelled` and stores nothing.
- The Copy addition `Sign-in failed: the sign-in could not be stored` (ruling 5).
- An exchange that finishes after the agent shut down stores the credential without restarting the agent (ruling 6). Superseded by ruling 11: shutdown cancels, and nothing is stored.

## Plan decisions at phase end

Decisions 1–20 of the plan stand as written; the phase changed none except Decision 18's Copy list (below). Two details were added during the tasks:
Decision 18's Copy list gained `Sign-in failed: the sign-in could not be stored` (ruling 5 above), and the Android
host's return flags gained `FLAG_ACTIVITY_NEW_TASK` (ruling 10, outside the Decisions).

- **Copy additions of Decision 18 (F10):** `Sign-in failed: the network failed` (a connection failure to the auth
  host) and `Sign-in failed: too many requests reached the sign-in` (the listener's 32-request cap, C12).
- **Owner-visible decisions:** 5 (the debug APK binds 1455), 15 (audit outcome `started`), 18 (the Copy additions),
  19 (the replace dialog on an API-key save while signed in), 20 (a restore gives a new `install_id`).

## Owner items (spec)

1. **OpenAI registration.** Confirm that PiDroid qualifies for OpenAI's self-serve SIWC program for open-source apps.
   Until then builds send upstream's `dynamic_agent_client`, as upstream pi does; a commercial trial id goes in
   `PIDROID_OPENAI_SIWC_CLIENT_ID` (C2).
2. **xAI.** No public terms for third-party clients or client registration were found; shipping it needs xAI's
   permission and PiDroid's own client.
3. **Anthropic subscriptions are not possible.** Anthropic's terms prohibit Claude.ai login in third-party apps;
   Anthropic stays API-key only (C3).
4. **The foreground service.** A `shortService` with a `Signing in…` notification for at most about 3 minutes (C4);
   the alternatives are reusing `AgentService` or no service.
5. **Optional later:** GitHub Copilot through PiDroid's own GitHub OAuth App and the documented Copilot SDK. That
   needs a GitHub OAuth App registration.

## Owner direction (2026-12-07)

The owner asked to support providers' sign-in the way pi-ai does, with no workarounds around pi-ai's built-in list;
to keep the loopback port; and to fix "one origin, one owner" by keying by provider, not address.

- **Next phases.** **2i:** key routes, bindings and approvals by provider plus origin, and ship pi-ai's built-in
  provider list unmodified (restore Qwen; re-audit the 13 skipped rows). **2j:** the remaining pi-ai sign-in flows
  (Copilot, Codex legacy, xAI, Kimi, Meta, Radius; device code). Cost if wrong: replanning.
- **Anthropic's Claude subscription flow is not built,** because of Anthropic's terms
  (code.claude.com/docs/en/legal-and-compliance, "Authentication and credential use"): they forbid third-party
  Claude.ai login and routing requests through plan credentials, and pi-ai's flow presents itself as Claude Code. The
  owner was told and offered API-account sign-in instead. Cost if wrong: the owner has no Claude subscription
  sign-in.

## Final review and close (2026-12-07)

The final whole-branch review (`2026-12-07-pidroid-v2-phase2h-sign-in-final-review.md`) found 0 Critical, 1 Important
and 9 Minor. The fix wave (7094bdf, 3d1305f, c0994ab) fixed I1, M1 and M2; the scoped re-review found them fixed with
only Minor residuals.

- Ruling: amend spec step 5: a Cancel during the token exchange wins; nothing is stored and the old credential stays.
  Cost if wrong: a user who cancels late must sign in again.
- Ruling: the fix wave took I1, M1 and M2; the other Minors carry per the final review's deferred-item table. Cost if
  wrong: a Minor lands one phase late.
- Ruling: park the remaining I1 race (a Cancel after the cancelled check but before `put_credential`; the window
  includes the `boot_lock` wait and `clear_failed`). The outcome is always truthful. Cost if wrong: a rare late Cancel
  still stores.

### Carried to Phase 2i (first task)

- Narrow the I1 race: check the cancel right before `put_credential` in `store_sign_in`, with no await between.
- Mark the owner call at the "exchange that finishes after the agent shut down" bullet superseded by ruling 11.
- Correct the race-window description in the `signin/session.rs` module doc.
- Task 14 review Minors: the architecture spec §7.3 Storage line still says `oauth` is "not yet written"; the "Decisions
  stand as written" line should note Decision 18's Copy addition; no app-level test pins the MCP connected-before-finish
  race.
- UX note for the v2-list UI review: after Cancel on the required picker, the refusal snackbar covers Send.
- Journey ids in the Phase 5 (J46–J48) and Phase 6 (J26–J28) design drafts collide with existing or 2i journeys:
  renumber when those phases are planned.
