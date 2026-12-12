# Journey audit, emulator fail-fast, debug heartbeat (read-only analysis, 2026-12-07)

Repo `/home/user/pidroid`, branch `claude/fervent-cannon-lvas0s` at `acf495d`. Nothing was edited, built or run.

## Part 1: journey audit

`ui/integration_test/app_test.dart` registers 53 distinct journeys. `grep -c pidroidTest(` returns 54 because
`export_restore` is registered twice: once as the test and once as its post-restore continuation (L1335).

**Costs** are estimates. No per-test `PASS <name> (<ms> ms)` log survives in the repo or on disk. The last full run
took 14m27s for 49 tests (`docs/testing/user-journeys.md` L758), about 18 s per test on average. I sized each test by
its turns, cards, drives (pickers, shade, browser) and fixed waits:

| Tier | Time per test |
|---|---|
| S | under 10 s |
| M | 10 to 30 s |
| L | 30 to 60 s |
| XL | over 60 s |

**The rule applied:** a journey stays (KEEP) if it is the only end-to-end proof of a user-visible flow. It goes
(DROP or MOVE) only if it tests a corner case (an error, validation, a redirect or expiry edge, a layout detail) and a
Rust or widget test covers the same thing. I name that test.

| # | Test (journey) | Verdict | Cost | Reason |
|---|---|---|---|---|
| 1 | `set_key_boots` (J1) | KEEP | M | First run: key, boot, required picker, first answer. The only proof of the first-run flow. |
| 2 | `home_shows_pinned_surface` (plan 1c) | DROP | S | Pins through `RustGateway().pinSurface`, not through the UI. `render_ui_inline_and_pin` covers render → Pin → Home end to end, and `ui/test/home_test.dart` `renders_pinned_in_order` covers the rendering. Dropping it also lets the script drop the `PIDROID_HELLO_SURFACE` define. |
| 3 | `approval_inline_allow_once` (J2/J3) | KEEP | S–M | The core approval flow: card → Allow → tool Done → answer. |
| 4 | `inbox_empty_after_answer` (1c) | DROP | S | About 8 later journeys already assert `Nothing needs you.` (J3 Always, J24, J28, J32, J8b, …), and `ui/test/inbox_test.dart` covers it. |
| 5 | `activity_lists_answer` (J17) | MERGE → `approval_always_and_revoke` (after its Permissions step) | S | One more Settings page on a journey that already visits Settings. The only end-to-end proof of the Activity page, so fold it in rather than drop it. Widget test: `settings_test.dart` `activity_lists_rows`; Rust: `broker.rs` and `ui_inbox.rs`. |
| 6 | `budget_roundtrip` (J17) | MERGE with #52 into one Budgets step at the end of the suite | S | Save → reopen is also covered by `settings_test.dart` `budget_limits_roundtrip`. Set the limit at the end, read it back, and check the used count there. |
| 7 | `render_ui_inline_and_pin` (J10) | KEEP | S–M | A surface in chat → Pin → Home. |
| 8 | `home_action_starts_turn` (J10) | KEEP | S | A Home action starts a turn. |
| 9 | `new_conversation_isolated` (J14/J6) | KEEP | M | New conversation, switch, isolation. It also greps `/files` on the device. |
| 10 | `instructions_saved_and_reach_model` (J16) | KEEP | S–M | Instructions are saved and reach the model. |
| 11 | `approval_deny_inline` (J3 Deny) | DROP | S–M | `shared_folder` already walks the same path end to end: Deny on a write card, `waitToolFailed`, file absent. `surface_link` denies a card too. Widget test: `approval_card_test.dart` `deny_is_once_unless_duration_picked`; Rust: `approvals.rs`. The extra "a read then fails" is a VFS fact (`vfs.rs`). |
| 12 | `approval_always_and_revoke` (J3/J5/J17) | KEEP | M | Always, Permissions → Revoke, the badge and an Inbox answer. All happy paths. |
| 13 | `files_search` (J6) | DROP | S–M | Three tool calls through the mock, with nothing new in the UI. Rust `fs_search.rs` (`grep_finds_in_files`, …) covers the tools. Search on the device is already walked by `new_conversation_isolated` (grep) and `shared_folder` (ls, grep). |
| 14 | `tool_row_and_thinking` (J27) | DROP | S | Duplicates `ui/test/conversation_test.dart` `expanded_row_shows_full_name_and_args` exactly: same path, `path: …` line, no `_pidroid`. Thinking is already desktop-only. |
| 15 | `skill_invoke_from_composer` (J28) | KEEP | M | Use a skill from the composer. |
| 16 | `skill_import_review` (J29) | KEEP, trim | L | Keep import → review → On → probe. MOVE the second half (edit → `Changed since review` → re-review → probe) to Rust `skills.rs` `changed_skill_unlisted_next_request` and `rewritten_and_reapproved_skill_lists_new_text`, plus `skills_page_test.dart` `skills_page_states_and_actions`. Both exist. The trim saves an edit card and two probes. |
| 17 | `skill_propose_add` (J30) | KEEP | M | Agent proposes a skill, Add from the Inbox. |
| 18 | `extension_skill_install` (J31) | KEEP, trim | M–L | Keep install from the Inbox → skill listed. MOVE the read-installed, write-refused and no-Delete checks to `ext_skills.rs` `read_installed_extension_and_write_refused` and `skills_page_test.dart` `skills_page_extension_skill_rows`. Both exist. |
| 19 | `web_fetch_html` (J8) | KEEP | M | Fetch a page: card → Allow page → converted text. |
| 20 | `request_grant_then_fetch` (J23) | MERGE → `web_fetch_html` | M | The same card, asked up front. Run request_grant → fetch with no card in J8's conversation. Covered by `web_fetch.rs` `request_grant_site_covers_other_pages` and `tool_view_test.dart` `request_grant_row_uses_view`. |
| 21 | `web_site_grant_and_redirect` (J8b/J8c) | MOVE (keep one step) | L | Redirect hops, the local-network card and Public Suffix List subdomain rules are corner cases of the broker. Rust coverage exists: `web_fetch.rs` `page_once_redirect_asks_for_hop`, `site_once_covers_same_origin_redirect`, `redirect_to_private_literal_asks_local_card`, `subdomain_grant_*`. Widget coverage exists: `approval_card_test.dart` `page_card_buttons`, `subdomain_button_hidden_without_domain`, `local_network_once_or_deny`, `card_shows_full_url_once`. Fold the one happy step, **Allow site (1 hour) → the next fetch asks nothing**, into `web_fetch_html`. |
| 22 | `codemode_card_in_chat` (J24) | KEEP | M | A script's nested call asks on the card. |
| 23 | `extension_fetch_card` (J26) | KEEP, trim | L | Keep install → the plain fetch asks on the card. MOVE the redirect hop to `ext_web_fetch_copy.rs`, which exists. |
| 24 | `surface_checkbox_toggles` (J10b) | MOVE | M | Checkbox state is covered by `inline_surface_test.dart` `inline_surface_state_survives_rows_below`, which exists. The long-message scroll is a layout check: add a user-message case beside `conversation_test.dart` `long_assistant_text_scrolls_the_feed`, which covers assistant text only. |
| 25 | `surface_updates_in_place` (J10c) | KEEP | M–L | A tracker surface updates in chat and on Home. A distinct user flow. |
| 26 | `drawer_navigation` (J21) | DROP | M | Every journey navigates through `goTo`. App-bar titles are asserted in `conversations_manage` and `approval_from_notification`; rows open their entries in `conversations_manage` and `new_conversation_isolated`. Widget tests: `shell_test.dart` `drawer_has_destinations_and_conversations`, `drawer_row_opens_conversation`. |
| 27 | `model_picker_reaches_model` (J22) | KEEP | M | Pick a model and level; the pick reaches the model. |
| 28 | `model_unavailable_requires_pick` (J22) | DROP | M | Corner case (pi-ai dropped a model), reached through a debug hook. Covered by `models.rs` `unavailable_conversation_model_needs_a_pick` and `model_picker_test.dart` `submit_model_unavailable_requires_pick`. |
| 29 | `settings_default_model` (J22) | KEEP | M | Set the default model in Settings. |
| 30 | `failed_run_retry` (J15) | KEEP (borderline) | M | An error path, but Retry is user-visible and this is its only end-to-end proof. Cheap, because the debug Durable retry base is 100 ms. Lower-level: `retry.rs` `retry_continues_conversation`, `conversation_test.dart` `retry_under_failure`. Owner's call. |
| 31 | `conversations_manage` (J14/J21) | KEEP | L | Pin, rename, search on the device keyboard, system Back. 3 drives. |
| 32 | `approval_from_notification` (J4/J5) | KEEP | L | The only proof of the notification shade. 2 shade drives. |
| 33 | `notify_opens_conversation` (J13) | KEEP | M | 1 shade drive. |
| 34 | `share_text` (J12) | KEEP | M | The system share sheet. |
| 35 | `surface_link` (J11) | KEEP, trim | M | Keep Allow → the link opens. The Deny half is a corner case: Rust `open_url.rs`, `open_url_test.dart`, `approval_card_test.dart`. |
| 36 | `shared_folder` (J7) | KEEP | L | The SAF picker. This is also now the end-to-end proof of card Deny (#11). |
| 37 | `attachments_pick_and_send` (J9) | KEEP, trim | XL | 3 pickers, a fixed 5 s pause after each, and the known `plan.txt` flake. MOVE the HEIC pick (a third picker) to the native `all/images` suite (HEIC prepared directly) and `PlatformImagesTest.kt`; the owner's Pixel checklist (item 33) already holds real HEIC. Saves a picker drive, about 25–30 s, and one flake opportunity. |
| 38 | `mcp_server_add_and_call` (J32) | KEEP, trim | M–L | Add an MCP server and use its tools. The `pidroid-mcp-count` and token-probe checks belong to `mcp_http.rs` `token_reaches_server_never_js`, which exists. |
| 39 | `mcp_server_unreachable` (J33) | DROP | M | Corner case (server down). Covered by `mcp_http.rs` `unreachable_server_does_not_block_conversation`, `turning_off_or_removing_dismisses_unreachable_notice` and `mcp_servers_page_test.dart` `lists_states_and_tools`, `delete_confirms`. If the owner wants Delete tested end to end, add it to the end of J32. |
| 40 | `prompt_template_use` (J34) | KEEP | M | Make a prompt and use it. |
| 41 | `conversation_save_markdown` (J35) | KEEP | M | The save picker. |
| 42 | `pi_package_import` (J36) | KEEP | L | Picker, review, import. |
| 43 | `provider_second_builtin` (J37) | KEEP | M | A second key and its model. |
| 44 | `provider_custom_keyless` (J38) | KEEP | M | A local LLM with no key. Happy path. |
| 45 | `provider_no_fallback` (J39) | MOVE | L | Corner case (a key removed or a provider deleted). Covered by `models.rs` `unavailable_default_needs_a_pick`, `providers_runtime.rs` `key_removed_mid_turn_fails_next_hop` and `model_picker_test.dart` `new_conversation_model_unavailable_requires_pick`, `required_picker_is_required`. The "has no key" picker is also seen end to end in J45. **Dependency:** J39 deletes J38's `lan` and resets the default to A, so J41 (or whatever replaces it) must stop re-adding `lan`. |
| 46 | `provider_custom_rules` (J40) | DROP | M | Form validation. Covered by `providers_config.rs` `save_errors`, `collisions`, `widened_ids_round_trip` and `custom_provider_page_test.dart` `save_error_keeps_form`. |
| 47 | `provider_custom_only` (J41) | MOVE | L | A configuration variant (spec C21). Lower-level coverage exists in `providers_runtime.rs` (`boot_gate`, `provider_neutrality`) and `model_picker_test.dart`. **Dependency:** `exportRestoreContinued` assumes a lan-only provider set (comment at L3489 and L4094). Before moving J41, check why: probably because built-in keys do not survive the restore. Keep J38's `lan` alive for it. |
| 48 | `sign_in_openrouter` (J42) | KEEP | L | Sign in through the browser. The optional `tap?` taps can each wait 6 s, up to 18 s in all. |
| 49 | `sign_in_chatgpt` (J43) | KEEP, trim | L | MOVE the cancel-first-attempt part to `signin_app.rs` `cancel_ends_and_frees_port` and `sign_in_sheet_test.dart` `waiting_text_and_cancel`. Both exist. Saves one browser drive. |
| 50 | `sign_in_expired_again` (J44) | DROP | XL | Corner case (expiry with a refused refresh). Covered by `signin_refresh.rs` `invalid_grant_expires`, `under_margin_refreshes_first`, `model_picker_test.dart` `sign_in_again_reason` and `providers_page_test.dart` `method_rows_per_status`. Two browser sign-ins plus a failed run. |
| 51 | `sign_out_both` (J45) | KEEP, trim | M | Sign out is a happy path. If J39 goes, keep one "conversation asks for another model" check here, which J39's removal leaves as the only end-to-end proof. |
| 52 | `budget_counts_requests` (J17) | MERGE with #6 | S | See #6. |
| 53 | `export_restore` (J18) | KEEP | XL | Export, change, restore, relaunch. The only proof of backup and restore. |

### Result

- **Counts:** 35 KEEP, 4 MERGE, 10 DROP, 4 MOVE.
- **Suite size:** 53 journeys become about 36: the 35 kept plus one merged Budgets journey.
- **Time saved:** about 4.5–5 min from the dropped and moved journeys, plus about 1.5 min from the trims (the HEIC
  pick, J43's cancel, J29's second half, J26's hop). That is roughly 6 min of a run of about 16 min.
- **Ordering fixes needed:** J39 ↔ J41 ↔ the export continuation (`lan`), #2 ↔ the define, and J26 no longer needs
  `revokePageTestGrants` after J8b.
- **Out of scope:** the native self-tests in `SelfTest.kt` (J19, J20, J25) were not audited. They are the only proof of
  kill, Stop and replay, so they would all be KEEP anyway.

## Part 2: why a failed emulator run hangs, and fail-fast

### The 10 minutes is run.cloud's idle timeout, not `TIMEOUT_S`

`TIMEOUT_S` is 25 min (`scripts/emulator-selftest.sh` L61). The 10 min comes from the emulator being created with
`--inactivity-timeout 10m` (L105). The session ends after 10 min with no input sent to the device. The loop's 30-second
`releasedAt` poll (L605–611) then notices and prints `FAILED: the emulator session ended`.

### How a failure turns into 10 silent minutes (`ui` suite)

1. **A drive fails, or a test times out while another app is in front.** Typical causes are a lost picker tap
   (`DRIVE-FAIL`) or `awayAndBack` giving up after 120 s. The app is now behind the picker, the shade or the browser.
2. **The Flutter framework moves on to the next test.** Its `setUp` logs `FAIL <previous>` (app_test L1325 →
   `_report`). Then its body calls `startApp` → `tester.pumpWidget` / `pump`.
3. **That pump waits for a frame that never comes.** The app is in the background, so no frame is scheduled; the code
   says so itself at L642–645 ("a pump would wait for ever").
4. **Nothing times the test out.** `IntegrationTestWidgetsFlutterBinding` is a `LiveTestWidgetsFlutterBinding`, whose
   `defaultTestTimeout` is `Timeout.none` (`flutter_test/lib/src/binding.dart` L2848 in the installed 3.50.1).
5. **The script keeps following logcat.** With no `SELFTEST DONE` and no input, run.cloud ends the session after
   10 min.

A second slow-failure mode happens when the app stays in front. The run continues through dependent journeys (one data
directory, in order), and each one fails at its own `waitFor` timeout of 5–60 s. After an early failure that cascade
can run until `TIMEOUT_S`.

### Signals that already exist, and what the script does with them

| Signal | Where it comes from | What the script does today |
|---|---|---|
| `FAIL <name>: …` | ui: `_report`, logged before the next test; native: `runTest` L334, `resumePending` L230/238 | Ignored inside the loop. Checked only after DONE (L645). |
| `DRIVE-FAIL <n>: …` | `drive()`, which tees it to `$DRIVE_LOG` and returns 1 | Discarded by `drive "${line#DRIVE }" \|\| true` (L556). Checked only after DONE (L640). |
| PiDroid's own crash or ANR dialog | `close_error_dialog`, which turns it into a DRIVE-FAIL | Same as DRIVE-FAIL: discarded. |
| `CRASH …` (FATAL EXCEPTION, fatal signal, debuggerd) | `FILTER` L534–537 | Already fails fast (L559–566). |
| App process died without a crash (LMK, ANR kill) | logcat `ActivityManager: Process app.pidroid.debug (pid N) has died` | Not filtered at all, so not seen. Note that kill, Stop and restore deaths are expected in `all`/`lifecycle`/`restore` and in the ui suite's `export_restore`. |
| No output at all | — | Only the first 90 s are watched (L614–618, ui suite). After that there is no silence check. |

The script does not act on FAIL or DRIVE-FAIL for two reasons. They are collected for the final verdict only. And each
`drive` is run with `|| true` so that the follower loop survives it.

Acting on them does not change any verdict. Every DRIVE-FAIL fails the run (L640), and so does every FAIL (L645). Aborting
early only gives up the results of the later tests, and in the `ui` suite those depend on the earlier ones anyway.

### Proposed change (small; all inside the follower loop)

```diff
@@ before the loop (≈L543)
+QUIET_S="${QUIET_S:-300}"   # no new PidroidTest line for this long: fail (below run.cloud's 10 min idle end)
+LAST_LINE=$SECONDS
+# Stops the run at once: the rest of the log, the app's last lines, exit 1 (the EXIT trap deletes the emulator).
+fail_fast() {
+  sleep 3
+  node -e "$FILTER" "$RAW" >"$LOG"
+  tail -n +$((PRINTED + 1)) "$LOG"
+  echo "FAILED (fail-fast): $1" >&2
+  grep -E 'Pidroid|pidroid|flutter|AndroidRuntime|FATAL|ActivityManager: (Kill|Process)' "$RAW" | tail -n 40 >&2 || true
+  kill "$LOGS_PID" 2>/dev/null || true
+  exit 1
+}
@@ L546-549
   node -e "$FILTER" "$RAW" >"$LOG"
   tail -n +$((PRINTED + 1)) "$LOG"
-  PRINTED=$(wc -l <"$LOG")
+  n_lines=$(wc -l <"$LOG")
+  [ "$n_lines" -gt "$PRINTED" ] && LAST_LINE=$SECONDS
+  PRINTED=$n_lines
@@ L556
-    drive "${line#DRIVE }" || true
+    drive "${line#DRIVE }" || fail_fast "drive $n failed: $(grep '^DRIVE-FAIL' "$DRIVE_LOG" | tail -1)"
@@ after L558 (grep -q 'SELFTEST DONE' "$LOG" && break)
+  if [ -z "${KEEP_GOING:-}" ] && grep -q '^FAIL ' "$LOG"; then
+    fail_fast "$(grep -m1 '^FAIL ' "$LOG")"
+  fi
@@ L559-566: the CRASH block becomes
-  if grep -q '^CRASH ' "$LOG"; then
-    sleep 3 ...; echo "FAILED: $PACKAGE crashed" >&2; kill ...; exit 1
-  fi
+  grep -q '^CRASH ' "$LOG" && fail_fast "$PACKAGE crashed"
@@ before L613 (the TIMEOUT_S check)
+  [ $((SECONDS - LAST_LINE)) -ge "$QUIET_S" ] && fail_fast "no test output for $QUIET_S s (the app is stuck, likely behind another app)"
```

Notes on the change:

- **Exiting from the drive loop works.** The `while … done < <(…)` loop runs in the current shell, so `exit` works and
  the EXIT trap deletes the emulator.
- **`KEEP_GOING=1` restores today's behaviour** of running to DONE and counting every failure. Use it when a full
  picture of the run is needed.
- **The `QUIET_S` watchdog covers hangs with no FAIL line.** Examples are a process that died without a crash line, or
  a kill test whose continuation never starts. 300 s is above the longest normal silent gap: about 60–70 s in
  `kill_resume_via_alarm` today, and the longest single ui test, which logs only PASS/FAIL, DRIVE and INFO lines.
  Do not set it at or above 600.
- **Optional extra:** add a `DIED` line to `FILTER` for `/ActivityManager: Process app\.pidroid\.debug \(pid \d+\) has
  died/`. Fail if no new PidroidTest line follows within 90 s. That catches a death faster than `QUIET_S`, while expected
  deaths (kill, Stop, restore) are followed by `INFO resume` within seconds. Probably not needed once the watchdog
  exists.
- **Comments to update:** the header (L19–21) should list the fail-fast exits, and the "Last runs" text in the catalog
  should say that a failed run now stops at its first failure.

**Effect:** a lost picker tap fails the run within seconds instead of after 10 min. A FAIL with the app in front fails
it at once, instead of after the dependent journeys time out one by one.

## Part 3: a shorter heartbeat in debug builds only

### What 60 s means today

- **Rust `HEARTBEAT_MS`** (`core/pidroid-core/src/waker.rs` L14) sets the alarm time:
  - `plan()` L62 arms `now + HEARTBEAT_MS` while work is active;
  - `app.rs` L1566 arms the boot backstop at `now + HEARTBEAT_MS`.
- **Kotlin `HEARTBEAT_MS`** (`Waker.kt` L175) only caps the wakelock of a boot started by the alarm (`holdForAlarm`,
  L133). It does not set when any alarm fires. A cap of 60 s is also ≥ a 10 s heartbeat, so **Kotlin needs no change**;
  at most its doc comment should say it mirrors the release value.
- **The tick is 30 s.** The alarm is moved forward on every reapply pass, and while the service runs that is every
  `AppConfig::tick`, 30 s (`app.rs` L146, used L1651). That is why the alarm "fires only if the process died": the
  heartbeat (60 s) is longer than the tick (30 s). A debug heartbeat of 10 s must come with a debug tick below it, or
  the alarm would fire in a live process during any active stretch longer than 10 s.

### Recommended change: debug-only `AppConfig` fields, set in `jni/mod.rs`

This follows the existing pattern. The debug APK's `jni/mod.rs` already sets debug-only config there:
`agent.retry_base_delay_ms = Some(100)` (L233, Durable retries), `agent.debug_tools` (L238) and `app_cfg.debug_sign_in`
under `#[cfg(feature = "test-hooks")]` (L254–261).

```diff
// core/pidroid-core/src/waker.rs
-/// While work runs, the alarm is re-armed this far ahead (ms): it fires only if the process died.
+/// While work runs, the alarm is re-armed this far ahead (ms): it fires only if the process died.
+/// The release value; the debug APK's is [`crate::app::AppConfig::heartbeat_ms`] (jni init).
 pub const HEARTBEAT_MS: u64 = 60_000;
 pub fn plan(wake: WakeState, now_ms: u64, paused: bool) -> WakePlan {
+    plan_with(wake, now_ms, paused, HEARTBEAT_MS)
+}
+/// [`plan`] with another heartbeat.
+pub fn plan_with(wake: WakeState, now_ms: u64, paused: bool, heartbeat_ms: u64) -> WakePlan {
     if paused { return WakePlan::OFF; }
     if wake.active {
-        return WakePlan::awake(now_ms.saturating_add(HEARTBEAT_MS));
+        return WakePlan::awake(now_ms.saturating_add(heartbeat_ms));

// core/pidroid-core/src/app.rs
 pub struct AppConfig { …
     pub tick: Duration,
+    /// How far ahead the heartbeat alarm is armed ([`HEARTBEAT_MS`]; debug APKs set it lower,
+    /// always above `tick`).
+    pub heartbeat_ms: u64,
 // AppConfig::new
             tick: TICK,
+            heartbeat_ms: HEARTBEAT_MS,
 // L1508
-        let awake = wake.is_some_and(|w| plan(w, now, false).wakelock_ms.is_some());
+        let awake = wake.is_some_and(|w| plan_with(w, now, false, self.cfg.heartbeat_ms).wakelock_ms.is_some());
 // L1538
-                let next = plan(wake, now, paused);
+                let next = plan_with(wake, now, paused, self.cfg.heartbeat_ms);
 // L1566
-            self.cfg.platform.backstop(now.saturating_add(HEARTBEAT_MS));
+            self.cfg.platform.backstop(now.saturating_add(self.cfg.heartbeat_ms));

// core/pidroid-core/src/jni/mod.rs, in the existing #[cfg(feature = "test-hooks")] block (L254)
+        // Debug only: the heartbeat alarm comes ~10 s after a kill (kill_resume_via_alarm), not ~60 s.
+        // The tick re-arms it well inside that, so it still fires only when the process died.
+        app_cfg.heartbeat_ms = 10_000;
+        app_cfg.tick = Duration::from_secs(4);
```

Why this keeps release at 60 s and keeps the proof:

- **Release cannot pick it up.** Release builds never compile the `jni/mod.rs` block. `scripts/test.sh` L178 already
  checks that the release `.so` carries no test-hooks symbols.
- **Desktop tests keep 60 s.** They build `AppConfig::new`, so `tests/app.rs` L99, L106, L179 and L801 keep testing
  the release value symbolically.
- **Pin the release value.** Add one unit test in `waker.rs` that asserts `HEARTBEAT_MS == 60_000` and that
  `AppConfig::new(..).heartbeat_ms == HEARTBEAT_MS`.
- **The emulator still proves the restart.** `kill_resume_via_alarm` still kills the process in the background and
  checks `START_REASON_ALARM` (SelfTest L733–735). Only the wait shrinks, from about 57 s to about 6–10 s.

**Smaller alternative (not recommended).** Write `#[cfg(feature = "test-hooks")] pub const HEARTBEAT_MS: u64 = 10_000;`
in `waker.rs` and set `app_cfg.tick` in `jni/mod.rs`. That is 3 lines. But desktop tests also run with `test-hooks`
(`scripts/test.sh` L45), so they would then test 10 s, and only the `--lib` pass would see 60 s.

**Cost of a 4 s debug tick.** The service is re-applied about 8 times as often while it runs, each time through
`Waker.apply` (alarm, wakelock, `AgentService.start`). That is acceptable in a debug build. 5 s also works; keep the
tick plus the reapply latency well under the heartbeat.

### Every test and assertion that depends on 60 s

| Where | What | Change needed |
|---|---|---|
| `SelfTest.kt` L576 `active_turn_arms_heartbeat` | `check(ahead in 55_000..61_000) { "… not ~60 s" }` | **Must change.** Make it e.g. `HB - 6_000..HB + 1_000`, which allows for the tick and slow polls. HB is a debug const `10_000L` mirroring jni, or better read from Rust through a debug op so it cannot drift. Also update the doc at L551–553 and the comment at L571–575. |
| `SelfTest.kt` L686–716 `kill_resume_via_alarm` and L728–765 its continuation | Implicitly waits for the alarm, about 57 s after the kill | No code change. The wait becomes about 6–10 s. |
| `SelfTest.kt` L84 `RECOVERY_MS = 90_000` and its checks at L764 and L1060 | Spec §4's 90 s kill-to-answer target | Still met, with a lot more margin. But the debug run then no longer evidences the release timing (60 s + boot + answer). Record that as accepted: the release value is pinned by the unit test, and the boot time is still logged (`restart to answered … ms`). Optionally tighten the debug check, e.g. to 40 s. |
| `core/pidroid-core/tests/app.rs` L99, L106, L179 (window `HEARTBEAT_MS - 5_000..=HEARTBEAT_MS`), L801 | Symbolic `HEARTBEAT_MS` | None with the recommended design. With the cfg-const alternative they would test 10 s. |
| `Waker.kt` L133/L175 | Wakelock cap of an alarm-started boot | None (60 s ≥ 10 s). Optionally update the doc. |
| `BackstopDelayTest.kt` L7 | Its own local `60_000L` | None (it tests the pure function). |
| `SelfTest.kt` L636, L660 (`boot_rearms_alarm`, `alarm_without_core_disarms`) | Literal 10 min alarm and 60 s wakelock | None (they do not depend on the heartbeat). |
| `scripts/emulator-selftest.sh` L104 comment | "The default inactivity timeout (60 s) ends the session while a test waits for an alarm" | Make it more accurate. Keep `10m`: the ui suite can go minutes without a drive. |

### Other waits over 10 s that a debug-only value could cut

- **The heartbeat wait in `kill_resume_via_alarm`** (about 57 s) is the only unconditional wait over 10 s on the
  native happy path.
- **Bounds that only cost time on failure:**
  - `waitFor(60_000, …)` at L738, L750, L823, L1009, L1045, L1052, L2328;
  - `Thread.sleep(60_000)` in `user_stop_pauses` L793 (the driver's terminate ends it within seconds);
  - `Thread.sleep(10_000)` after `killProcess` / `Restore.begin`;
  - ui `waitFor` / `awayAndBack` / `waitOffscreen` timeouts.
- **Already shortened in debug:** the Durable retry base is 100 ms (`jni/mod.rs` L233), so `failed_run_retry` is quick.
  MCP connect retries are only 250 ms and 1 s.
- **`STALL_MS = 10_000`** (`core/test-support/src/mock_provider.rs` L106, `MockProvider.kt` L34) is exactly 10 s, used
  three times in `lifecycle`. It could go to about 5 s, but `active_turn_arms_heartbeat` polls for up to 8 s inside the
  stall and the continuation waits `STALL_MS - 2_000`. Retune both together. A small saving.
- **Not debug values, but test pacing worth knowing:**
  - `attachments_pick_and_send`: three fixed 5 s pauses after picks (15 s);
  - J42's three `tap?` taps, each waiting up to 6 s when Chrome's first-run screens do not show (up to 18 s);
  - drive `sleep 2`/`sleep 4` steps.
- **Not waited on:** `GRACE_MS` (120 s), `AWAKE_CAP_MS` (1 h; the self-test uses the `awakePause` debug op) and
  `FAILED_RESUME_RETRY_MS` (1 h). No test waits for these.
