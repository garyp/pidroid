# Download Notification: Progress, ETA, Pause/Resume/Cancel Actions

Follow-up to the UIDT download engine migration (`docs/superpowers/plans/2026-08-06-uidt-download-engine.md`). A user testing the built APK reported: the notification now appears (the `POST_NOTIFICATIONS` fix works), but it's static — no progress bar, no percentage, no way to act on it from the notification itself.

## Scope (confirmed with the user)

1. **Cancel** action button — always available while a download notification is up.
2. **Pause** action button while running; **Resume** (their word: "Unpause") when paused. Pause must work like the existing automatic Wi-Fi-loss pause (`abortAttempt`/`blocked_metered`): stop the transfer, preserve bytes, but — unlike the automatic case — must NOT auto-resume when conditions change. Only an explicit Resume tap (or the in-app equivalent) restarts it.
3. Determinate progress bar when total size is known, indeterminate when not.
4. Remaining-time estimate (à la `DownloadManager`'s own notification), based on current speed and remaining bytes. Confirmed acceptable effort — a simple bytes/sec tracker plus a formatted "remaining ÷ speed" string, not separate heavy lifting.
5. Percentage shown in the notification's **subtext** (`NotificationCompat.Builder.setSubText()`) so it's visible even when the notification is collapsed.

## Key architectural decision: manual notification lifecycle

The current notification uses `JobService.JOB_END_NOTIFICATION_POLICY_REMOVE` — the OS auto-removes it the instant the UIDT job ends. Pausing must cancel the job (that's what "not running until you say so" means for a UIDT-scheduled download), so under the current policy, pausing would make the notification vanish — exactly the opposite of "show Paused + Resume + Cancel."

**Fix:** switch to `JOB_END_NOTIFICATION_POLICY_DETACH` (leaves the notification exactly as it is when the job ends, doesn't touch it) and make the notification's entire lifecycle explicit — the engine posts/updates/cancels it itself for every state transition, the same way `AgentService.refreshNotification` already manages its own notification, rather than leaning on JobScheduler's post-hoc removal. `cancelNotification()` already exists and is called at the real terminal points (complete/failed/cancelled/removed) — those calls become load-bearing instead of a backstop once `DETACH` is in effect.

## Design

### New status: `"paused"`

- Persisted (`DownloadRequestMetadata.paused: Boolean = false`, `DownloadRequestStore.updatePaused(id, value)` mirroring `updateAllowMetered`), so a paused download stays paused across app/device restarts — it must NOT be picked up by `rescheduleLiveDownloads()`'s boot-time sweep.
- `Classification.classify()` gains a `paused: Boolean` parameter, checked right after the terminal-phase checks (`COMPLETE`/`PERMANENT_FAILURE`) and before everything else — a paused download reports `"paused"` regardless of what the network/phase state would otherwise classify it as.
- `DownloadEngine.pauseDownload(id)`: `state.stopCurrentAttempt(StopReason.ABORT)` (preserve bytes, same primitive `abortAttempt` uses) + demote `RUNNING`→`NOT_ATTEMPTED` (compare-and-set) + `UidtScheduler.cancelJob(...)` (the actual "don't auto-resume" mechanism — a cancelled job cannot be constraint-redispatched) + `requestStore.updatePaused(id, true)` + `emitCurrentState(id)`.
- `DownloadEngine.unpauseDownload(id)`: `requestStore.updatePaused(id, false)` + reschedule. Extract the "requeue if idle, scheduleJob, throw IllegalStateException on refusal, emitCurrentState" tail of `forceResume` into a shared private helper both `forceResume` (which additionally flips `allowMetered` for the blocked-metered case — that stays exclusive to `forceResume`) and `unpauseDownload` (which must NOT touch `allowMetered` — resuming from a user-initiated pause carries no statement about network preference) call.
- `rescheduleLiveDownloads()`: skip any id where `metadata.paused == true`.

### Notification content + refresh

- Speed tracking: a lightweight per-download rolling estimate (e.g. bytes-since-last-tick / time-since-last-tick, smoothed) updated at the same throttled progress-tick point that already exists (`PROGRESS_PERSIST_INTERVAL_BYTES`-gated, `DownloadEngine.kt`'s `runAttempt` progress path around the existing throttled `emitCurrentState` call). Store per-download (in `DownloadState` or an adjacent map — implementer's call based on what's cleanest against the existing per-attempt state).
- `buildNotification()` rewritten to take a richer state (status, bytesDownloaded, totalBytes, speed) and produce: title (existing), content text (bytes/total + speed, or just bytes if speed isn't available yet), `setSubText("<pct>%")` when total is known, `setProgress(100, pct, indeterminate=false)` when known / `setProgress(0,0,true)` when not, and the right `Notification.Action`s for the current status (Cancel always; Pause when running; Resume when paused).
- Refresh hook: wherever `emitCurrentState` already fires for a live (non-terminal) download with an active/paused UIDT association, also refresh the notification via plain `NotificationManager.notify(id, buildNotification(...))` — same throttle as progress persistence for the byte-count-driven ticks, but immediate (unthrottled) for actual status transitions (paused/resumed/running) so the action buttons update right away, not on the next throttled tick.
- Terminal points (`complete`, `failed`, `cancelDownload`/`removeDownload`) keep calling `cancelNotification()` as they already do — now the ONLY thing that removes it, since `DETACH` no longer does.

### Actions via a new `BroadcastReceiver`

- New `<receiver>` in the plugin's `AndroidManifest.xml`, `android:process=":downloader"` (same process as the two existing `<service>` entries) and `android:exported="false"` — so its `onReceive` can call `DownloadEngine.pauseDownload`/`unpauseDownload`/`cancelDownload` **directly, same-process, no Messenger IPC needed** (unlike everything `DownloaderPlugin.kt` in the main process has to route through).
- Three actions distinguished by intent extra or action string (implementer's call): pause, resume, cancel, each carrying the `downloadId`.
- `PendingIntent.getBroadcast(...)` built per-notification, `FLAG_IMMUTABLE`, unique per downloadId+action (distinct request codes, matching `MainActivity.shareFile`'s existing `PendingIntent.FLAG_UPDATE_CURRENT or FLAG_IMMUTABLE` pattern).

### Wire plumbing (Kotlin → Rust → guest-js → React)

Same four-layer pattern `forceResume`/`forceRestart` already established:
- `DownloadIpcProtocol.kt`: new `CMD_PAUSE_DOWNLOAD`/`CMD_UNPAUSE_DOWNLOAD` constants.
- `DownloadEngineBindService.kt`: two new branches in `handleCommand`, mirroring `CMD_FORCE_RESUME`'s shape (call the engine, `replyResult`/`replyError`).
- `DownloaderPlugin.kt`: two new `@Command` methods, **posted to `cmdThread`** (per the Task 13 threading model — do not block the main thread), registering/reusing the caller's `Channel` the same way `forceResume`/`forceRestart` do.
- Rust `models.rs`/`lib.rs`/`mobile.rs`/`desktop.rs`: new commands. **Critically, add them to `build.rs`'s `COMMANDS` const and `permissions/default.toml` in the SAME task/commit as `lib.rs`'s `generate_handler!`** — this is exactly the gap (finding C1) that left `forceResume` silently rejected at runtime for the entire original PR #104 until the whole-branch review caught it. Do not repeat it.
- `guest-js/index.ts`: `pauseDownload(downloadId): Promise<void>`, `unpauseDownload(downloadId, onEvent): Promise<{downloadId:number}>` (needs a Channel like `forceResume` — resuming re-enters "live" state and should keep emitting progress events to the caller).

### React UI (`LocalModelSection.tsx`)

- `DownloadingSubState` gains `"paused"`.
- Render block: `paused` → "Paused" hint + Resume button (→ `handleUnpause`, mirroring `handleForceResume`'s optimistic-update shape) + (existing) Cancel button. Add a Pause button to the `running` case (mirroring the same optimistic-update shape, → `handlePause`).
- New unit tests in `tests/local-model-force-cellular.test.tsx` (or wherever the existing `handleForceResume`/`handleForceRestart` tests live) for the new handlers/render paths.

### Tests

- **Robolectric** (new — nothing in this repo uses it yet, see the chat discussion above for why the three existing Kotlin JUnit files deliberately don't need it): add `testImplementation("org.robolectric:robolectric:<latest 4.x>")` + `@RunWith(RobolectricTestRunner::class)` to the file-downloader plugin's `build.gradle.kts`/test setup. New `NotificationContentTest.kt` (or similar) verifying, across states (running-determinate, running-indeterminate, paused, and a couple of byte/total combinations): the built `Notification`'s title, subtext percentage, progress values, and that the expected `Notification.Action`s (and only those) are present with `PendingIntent`s targeting the new receiver with the right extras. This is genuinely new capability for the module — it can also test the ETA/speed formatting logic in isolation if that's extracted as a pure function (recommended: keep speed→ETA-string formatting as a standalone pure function testable with plain JUnit, only the `Notification.Builder` assembly itself needs Robolectric).
- **Convert `tests/android/notifications.spec.ts` to Robolectric** (confirmed with the user): its two core assertions — the manifest declares `POST_NOTIFICATIONS`, and `checkSelfPermission` reflects grant/revoke — map directly onto Robolectric's `ShadowPackageManager`/`ShadowApplication` permission-grant shadows, no real device needed. Move these into the new `NotificationContentTest.kt` (or a sibling `PermissionTest.kt`) and delete the emulator spec once the Robolectric equivalent is verified passing. Do NOT convert `file-downloader.spec.ts`'s two notification tests (`hasVisibleNotification`-based) — those prove a notification actually became visible on a real device, which Robolectric's shadow cannot attest to; they stay emulator-based.
- **`ClassificationTest.kt`**: extend for the new `paused` parameter across the existing table-driven cases.
- **Playwright E2E**: mock `pauseDownload`/`unpauseDownload` in `tests/e2e/fixtures/tauri-mock.ts`, extend `tests/e2e/local-model-settings.spec.ts` for the Pause/Resume UI flow.
- **Android emulator** (mandatory per AGENTS.md for worker-side/plugin changes): a real tap on each notification action actually reaches the engine (this is the one thing Robolectric can't prove — real `PendingIntent`→`BroadcastReceiver` delivery across a real notification tap), and that a paused download's `paused` flag survives an app/device restart and is NOT picked up by the boot reschedule sweep. Use `adb shell uiautomator dump` (parsed from the TS harness, same idiom as the existing `dumpsys`-parsing helpers in `tests/android/helpers/emulator.ts`) to find and tap the real notification action buttons by resource-id/text — this is a real capability gap the suite has today (it can only *inspect* notifications via `dumpsys`, never interact with them) and is the only reliable way to prove a tap on Pause/Resume/Cancel actually reaches the engine. Do NOT adopt the full `androidx.test.uiautomator` Kotlin library or Espresso — both would mean standing up a third, parallel instrumented-test mechanism (`androidTest`/`connectedAndroidTest`) alongside the existing TS+CDP harness and Kotlin JUnit for no capability this repo doesn't already get more cheaply from the CDP-based approach (Espresso; its WebView variant is strictly weaker than `evaluateInTarget`) or from the plain `uiautomator dump` CLI (UI Automator's real value here, without the library). While in this area, also harden `tests/android/helpers/emulator.ts`'s `isPermissionDialogForeground()` — currently a best-effort regex over `dumpsys window`, explicitly flagged in its own doc comment as not a stable format — with a `uiautomator dump`-based element lookup for the same purpose (find the real Allow/Deny button by resource-id), which can also directly drive a real tap through the dialog instead of only detecting it.

## Tasks

1. **Kotlin: `paused` dimension** — `DownloadRequestStore` field + `updatePaused`, `Classification.classify()` + `ClassificationTest.kt`, `DownloadEngine.pauseDownload`/`unpauseDownload` (extracting the shared reschedule helper from `forceResume`), `rescheduleLiveDownloads()` skip. **Done** — commits `1e3b1a9` + `c52f548` (the latter closing two review-found gaps: `pauseDownload` no longer persists on a terminal-state race, and `forceResume`/`forceRestart` now clear `paused` instead of leaving it stale once they become independently callable via Task 5's IPC).
2. **Kotlin: notification rewrite** — speed/ETA tracking, `buildNotification()` rewrite (progress/subtext/content text), `DETACH` policy switch, refresh hook wired into `emitCurrentState`'s call sites, explicit terminal-point `cancelNotification()` audit. **Done** — commits `6cb5525` + `3219c11` (the latter closing a real race between the notification refresh and a concurrent `cancelDownload`, dropping `buildNotification`'s caller-supplied `actions` parameter in favor of internal computation to structurally prevent the two-call-site drift Task 3 would otherwise have been exposed to, and adding the speed-sample unit tests that were missing).
3. **Kotlin: actions receiver** — new `BroadcastReceiver`, manifest `<receiver>` entry, `PendingIntent` wiring into `buildNotification()`. **Done** — commit `4e35958`, reviewed clean.
4. **Robolectric infra + notification tests** — add the dependency, `NotificationContentTest.kt` covering content + actions across states; extract ETA-formatting as a pure, plain-JUnit-testable function; convert `tests/android/notifications.spec.ts`'s permission-declare/grant/revoke assertions into this same Robolectric suite and delete the emulator spec once verified.
5. **Wire plumbing** — `DownloadIpcProtocol`, `DownloadEngineBindService`, `DownloaderPlugin.kt` (on `cmdThread`), Rust (`models.rs`/`lib.rs`/`mobile.rs`/`desktop.rs` **+ `build.rs` COMMANDS + `permissions/default.toml` in the same task**), `guest-js`.
6. **React UI** — `paused` state, Pause/Resume buttons + handlers, unit tests.
7. **Playwright E2E** — mock updates, Pause/Resume flow coverage.
8. **Android emulator verification** — real notification-tap → action delivery (via `uiautomator dump`-based element finding, see the Tests section above), paused-survives-restart, boot-sweep exclusion; also harden `isPermissionDialogForeground()` the same way. Mandatory per AGENTS.md; run via `npm run test:android` (or a targeted subset) before this plan is considered complete. Cannot be run in this sandbox (no `/dev/kvm`) — implementer verifies via `npm run test:android:build` (compile-only) and flags the real emulator run as needed before merge, same disclosed limitation as every prior task this session.

Executed via subagent-driven development (implementer + reviewer per task, same process as the UIDT migration and the Task 12/13 fix round), on top of the current branch tip.
