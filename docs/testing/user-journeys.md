# PiDroid v2 user journeys (Phase 1, as built)

The happy-path journeys a user takes through the app at the end of plan 1d, and the emulator
test that walks each one end to end. A journey test drives the real UI on a run.cloud Android
emulator (API 36) against the real Rust core, the real JS runtime (Pi Durable 1.6.1 on QuickJS),
the real isolated converter and the real Android host. Only the model and the external web are
mocked, by the debug build's in-app server on `127.0.0.1:18080` (`MockServer.kt`; the debug core
rewrites the provider's origin and `http://page.test` to it).

Sources: `ui/android/README.md`, the plans and rulings in `docs/superpowers/plans/` (1c, 1d), spec
§7.1, §7.3, §7.4 and §7.6 (`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`),
and the UI code in `ui/lib/`.

## How the journeys run

- **`ui` suite** (`scripts/emulator-selftest.sh ui`): `ui/integration_test/app_test.dart`, the
  app's own widget tree on the real core, one fresh data directory, tests in order (each builds on
  the ones before). The mock model is scripted by markers in the user's message:
  - `pidroid-call:<tool> <json>`: the model calls any tool; the next answer is
    `Tool result: <what the tool returned>` (or `Tool error: …`), so the test sees the tool's real
    output (folded to one line, Markdown marks dropped).
  - `pidroid-probe:<needle>`: `Probe found` when the request carries `<needle>` outside the
    user's message (the system prompt).
  - `pidroid-attach-echo`: lists the images the request carries (type and pixel size read from
    their bytes) and the attachment paths its text names.
  - `pidroid-fail-runs:<token>`: the first 4 requests (one run and Durable's 3 retries) get 500.
  - the plan 1c/1d markers `pidroid-tool-write`, `pidroid-render-ui`, `pidroid-grep`.
- **Drives.** What only the device's own UI can do (the system photo and document pickers, the
  folder and save pickers, the notification shade, Home, Back, the keyboard, the restore screen)
  the test asks the run's driver for: it logs `DRIVE <n> <commands>`, and the script runs them
  through the runcloud CLI (`press-button`, `swipe`, `tap` on an accessibility node found by its
  label, `type-text`, `upload-media`, `launch-app`, `terminate-app`, `open-url`). The test then
  waits for the effect; while another app or the shade is in front no Flutter frame comes, so
  those waits read the core's streams instead of pumping. A `DRIVE-FAIL` fails the run.
- **Native suites** (`scripts/emulator-selftest.sh all`): `SelfTest.kt`, used only where the
  journey is an Android-side event the Flutter test cannot outlive (a process kill, a force stop).

Components: **UI** (Flutter, `ui/lib`), **frb** (flutter_rust_bridge, `crate::ui::api`), **core**
(Rust: `App`, broker/policy/grants, egress, VFS, budgets, surfaces), **JS** (Durable harness and
the built-ins in `runtime-js/src/builtins`), **mock** (model, test web pages), **Android**
(Kotlin: pickers and `HostChannel`, `ApprovalNotifier`/`ApprovalReceiver`, `DeviceProvider`,
`SafTrees`/`SafFs`, `ConvertService` and `PlatformImages`, `AgentService`/`Waker`/`UserStop`,
`RestoreActivity`).

## Journeys

### J1. First run: set the provider key

- **Preconditions:** fresh install (debug build), no key.
- **Steps:** open the app; Chat says what is missing; Settings → Provider key; paste the key;
  Save; Settings → Diagnostics.
- **Expected:** Chat shows `PiDroid: missing_key`; after Save, `Key saved.`; Diagnostics shows
  `running` within 20 s.
- **Crosses:** UI → frb → core (sealed secret store, Keystore-wrapped key file) → JS boot.

### J2. Chat a turn and get an answer

- **Preconditions:** key set (J1).
- **Steps:** type a message in the composer; Send.
- **Expected:** the user bubble, then the streamed answer (`Hello there.`) in the conversation.
- **Crosses:** UI composer → frb `submit` → core egress (model budget, `model:` grant) → JS
  Durable turn → mock model → back through the conversation watch.

### J3. Approval-gated tool from the chat card: Allow once, Always, Deny

- **Preconditions:** key set; no grant for the path.
- **Steps:** a turn whose model calls `write` on a `/files` path; the trusted approval card shows
  inline under the tool row; answer **Allow** (scope Once), or **Always** then **Allow**, or
  **Deny**. After Always, the same write again; then Settings → Permissions → **Revoke**; then
  the write once more.
- **Expected:** Allow once: the write runs once and the answer follows. Always: the next same
  write runs without a card; Permissions lists the grant (target the path); after Revoke it asks
  again. Deny: the tool row turns Failed, the model gets an error, and a later `read` of the path
  fails (nothing was written).
- **Crosses:** UI (trusted `ApprovalCard`) → frb → core broker (pending approvals in
  `policy.db`, grants, `fs:/files:write`) → JS (`approvals`, Durable park/resume, upstream
  `write`) → VFS.

### J4. Approval from a notification: Allow once, Deny, tap to the Inbox

- **Preconditions:** key set; a turn parked on a write approval; the app goes to the background.
- **Steps:** press Home; pull down the shade; **Allow once** (then a second write: **Deny**; then
  a third: tap the notification itself); reopen the app.
- **Expected:** the notification "PiDroid asks: write" appears only in the background; Allow once
  runs the write and the turn finishes while the app is in the background; Deny ends the call with
  an error; tapping the notification opens the Inbox with the card, where Allow answers it.
- **Crosses:** core (`HostBridge.showApprovals`) → Android `ApprovalNotifier` (posting,
  `PendingIntent`s needing unlock) → `ApprovalReceiver` → core `answer` → JS resume → UI on return.

### J5. Approval from the Inbox

- **Preconditions:** a pending approval.
- **Steps:** the Inbox tab shows a badge with the count; open it; **Allow** the card.
- **Expected:** the badge shows `1`; the card in the Inbox; after Allow `Nothing needs you.` and
  the conversation continues.
- **Crosses:** UI Inbox → frb `watch_inbox`/`answer_approval` → core broker → JS.

### J6. Read and search files in `/files`

- **Preconditions:** files written by earlier journeys.
- **Steps:** turns whose model calls `ls`, `find` and `grep` on `/files`.
- **Expected:** no approval (`fs:/files:read` is allowed by default); the results name the files
  and the matching line (`always.md:1: third`).
- **Crosses:** JS (`fs-search` built-in) → core VFS host calls (Rust regex and globs).

### J7. A `/shared` folder through the Storage Access Framework

- **Preconditions:** a folder with a file on the device (the debug documents provider, "PiDroid
  test docs").
- **Steps:** Settings → Folders → **Add folder**; pick it in the system folder picker (**Use this
  folder**, **Allow**); in Chat, `ls` and `grep` in `/shared/<name>`; a `write` there; Folders →
  **Forget**; `ls` again.
- **Expected:** Folders lists `/shared/testdocs`; ls and grep read it without asking (the pick's
  read grant); the write asks (Deny it: nothing is written); after Forget the list is empty and the
  read is refused.
- **Crosses:** UI → Android picker (`OpenDocumentTree`) → `SafTrees` → core
  (`add_shared_tree` grant) → JS `fs-search` → core VFS → Android `SafFs` (`safCall`) →
  documents provider.

### J8. Fetch a web page

- **Preconditions:** a page on the test web server.
- **Steps:** a turn whose model calls `web_fetch` on `http://page.test/page/article.html`; the
  card asks for `net:http://page.test`; **Allow**.
- **Expected:** the answer carries the page as text (`HTTP 200 …`, the heading, the paragraph,
  the list) and none of its script or style text.
- **Crosses:** JS (`web-fetch` built-in) → core egress (grant, SSRF filter, origin rewrite to the
  local server) → Android `ConvertService` (isolated process, html2text) → JS → mock model.

### J9. Attach photos (including HEIC) and a file in the composer

- **Preconditions:** a JPEG photo in the gallery; a HEIC photo and a text file in Downloads (a
  file from PiDroid's own providers is refused: F2).
- **Steps:** Attach → Photos and videos (the system photo picker: pick the photo, Done);
  Attach → Files (the document picker: the HEIC, then the text file); three chips; Send.
- **Expected:** the chips show the names; after Send the chips clear and the model gets two
  JPEG images (the HEIC decoded by the platform's media service, both prepared in the isolated
  converter) and the text file's `/inbox/attachments/` path.
- **Crosses:** UI → Android pickers (`PickMultipleVisualMedia`, `OpenMultipleDocuments`) →
  `Attachments` staging → frb `import_attachment` → core `/inbox` → JS `attachments` built-in
  (`fitImage`) → core image prepare → Android `PlatformImages` (`MediaMetadataRetriever`) and
  `ConvertService` → mock model.

### J10. `render_ui` surface: inline, action, pin to Home, action from Home

- **Steps:** a turn whose model calls `render_ui`; the surface draws inline; **Pin to Home**;
  Home shows it; tap its button on Home.
- **Expected:** the surface inline and on Home; the action becomes a turn marked `Action`
  (`Action: sign_in`) in its conversation.
- **Crosses:** JS (`a2ui` built-in, `@a2ui/agent` compile) → core (surfaces store, size limits) →
  UI (`a2ui_flutter`, PiDroid catalog) → frb `submit_ui_message` → JS.

### J11. Open a link from a surface (link card)

- **Steps:** a surface whose button calls `openUrl("tel:5550100")`; tap it; the trusted link card
  (in a dialog) shows the exact URI; **Deny**; tap again; **Allow** (Once).
- **Expected:** Deny closes the card and nothing opens; Allow opens the phone app with the
  number; Back to PiDroid.
- **Crosses:** UI `openSurfaceLink` → frb `open_link` → core broker (`device:intents.open`,
  pending approval) → Android `DeviceProvider` (`ACTION_VIEW`).

### J12. Share text from a turn

- **Steps:** a turn whose model calls `share` with a text; the card shows the text; **Allow**;
  Back from the share sheet.
- **Expected:** the system share sheet opens over the app; the tool returns `Opened the share
  sheet for the text.`
- **Crosses:** JS (`device` built-in) → core `device_call` (`device:share`, approval) → Android
  `DeviceProvider` (chooser from the resumed activity).

### J13. An agent notification opens its conversation

- **Steps:** a turn whose model calls `notify`; open another conversation; Home; tap the
  notification in the shade.
- **Expected:** the notification (`Journey reminder`) is posted without asking; tapping it opens
  Chat on the conversation that posted it.
- **Crosses:** JS (`device` built-in) → core (`device:notify.post`, allowed) → Android
  `DeviceProvider` (channel `agent_messages`, route `chat:<id>`) → `MainActivity` route → UI.

### J14. Multiple conversations: new, switch, rename, pin, search, Back

- **Steps:** Chat → back arrow to the list → **New conversation**; a turn; back to the list; long
  press → **Rename**; long press → **Pin**; type in the search field; open a row; system Back;
  open another row.
- **Expected:** each conversation shows only its own entries; the renamed title in the list and
  the app bar; the pinned row first with its pin icon; the search filters the titles; system Back
  returns from a conversation to the list, not out of the app.
- **Crosses:** UI → frb (`new_conversation`, `open_conversation`, `set_conversation_meta`,
  `watch_conversations`) → core → JS (`conversation-meta`, Durable conversations).
- **Resolved (a test-binding artifact, not an app bug):** in `ui:conversations_manage`, after
  **Pin** and **Rename** from the list's long-press sheet, taps on the pressed row did nothing.
  The sheet opens while the test's finger is still down, and the `Navigator` cancels active
  pointers on a push; under the live test binding that synthesized `PointerCancelEvent` counts
  as a device event, which by default is dropped after it has used up the pointer's hit test,
  so the recognizers never see it and the test's own pointer-up is dropped too. The row's tap
  and long-press recognizers then stay on that dead pointer. On a real device the cancel
  reaches them, so the app works by hand. The suite now propagates device events
  (`ui/integration_test/live_binding.dart`), which also lets `DRIVE tap` reach the app;
  regression test `ui/test/conversation_list_live_test.dart`.

### J15. A failed run, then Retry

- **Steps:** a turn whose every model attempt fails (500 four times); **Retry** under the failure
  line.
- **Expected:** `Last run failed: …` and **Retry** in the conversation; Retry answers and the
  failure line goes. A run cut off by runtime crashes (reason `interrupted`, `restart_limit` or
  `faulted`) also adds a "A reply was cut off" notice with **Retry** to the Inbox; a model error
  does not (`RETRYABLE` in `runtime-js/src/harness-adapter.ts`).
- **Crosses:** core egress → JS Durable retries and `runFailure` → UI live state → frb
  `retry_conversation` → JS `continue`.

### J16. Standing instructions

- **Steps:** Settings → Instructions; type; Save; reopen; send a turn.
- **Expected:** `Instructions saved.`; the text survives reopening; the next model request carries
  it (system prompt section `user_instructions`).
- **Crosses:** UI → frb → core (`config/instructions.md`, outside the VFS) → JS
  (`user-instructions` section) → mock model.

### J17. Settings: budgets, permissions, activity

- **Steps:** Settings → Budgets (set the requests limit; reopen); Permissions (J3); Activity.
- **Expected:** the limit survives; `Requests: <n> of 500` counts the day's model requests;
  Permissions lists and revokes grants; Activity lists `ApprovalAnswered`.
- **Crosses:** UI → frb → core (`ModelBudget`, grants, audit log in `policy.db`).

### J18. Export and restore

- **Steps:** Settings → Backup → **Export…**; the system save picker (a folder, Save); passphrase
  twice; Export. Change something (the instructions). **Restore…** → Restore; the system file
  picker (the backup); the native restore screen: passphrase, **Check backup**, **Replace all
  data**.
- **Expected:** `Saved: <n> files, <size>` and the file in the folder; the app closes, the restore
  screen runs in `:restore`, and the app comes back running (the key kept) with the backup's data
  (the old instructions, the renamed conversation).
- **Crosses:** UI → Android `HostChannel` (`CreateDocument`, `OpenDocument`) → core `export`
  (age) → Android `Restore.begin` (shutdown, process kill) → `RestoreActivity` (`:restore`) → core
  `inspect_archive`/`restore` → relaunch → core init → UI.

### J19. The app is killed mid-turn and resumes

- **Steps:** a long turn; the app goes to the background; the process dies.
- **Expected:** the heartbeat alarm restarts the process (start reason `ALARM`), the core resumes
  the turn, and it is answered within 90 s of the kill.
- **Crosses:** core waker → Android `Waker` (alarm, wakelock, `AgentService`) →
  `PlatformReceiver` → core boot and Durable recovery → mock model.

### J20. User Stop

- **Steps:** while a turn runs, the user stops the app (Task Manager Stop or force stop); later
  the process starts without the app being opened; then the user opens the app.
- **Expected:** that start stays paused (no model call, no service, no alarm) until the app is
  opened; opening it resumes the turn, which is answered.
- **Crosses:** Android `UserStop` (exit reasons, `wasForceStopped`) → core init `paused` →
  `MainActivity.onResume` (`UserStop.clear`, `Native.appOpened`) → core resume → JS → mock.

## Coverage

Before: what the emulator tests covered when Phase 1 was built (`ui` suite of plan 1c/1d and the
native suites). After: the test that walks the journey now. `ui:` is a test in
`ui/integration_test/app_test.dart`; `all/<suite>:` a native self-test in `SelfTest.kt`.

Last runs (2026-11-28, run.cloud API 36): `ui` 24 of 25 pass (`conversations_manage` fails, see
J14); `all` 38 of 38 pass.

| Journey | Before | After (test) |
|---|---|---|
| J1 First run, key | fully: `ui:set_key_boots` | `ui:set_key_boots` (now also checks Chat's `missing_key` first) |
| J2 Chat a turn | fully: `ui:approval_inline_allow_once`, `ui:new_conversation_isolated` (answers shown) | same |
| J3 Card: Allow once / Always / Deny | partly: Allow once only (`ui:approval_inline_allow_once`) | `ui:approval_inline_allow_once`, `ui:approval_always_and_revoke`, `ui:approval_deny_inline` |
| J4 Notification approvals | partly: `all/notify` builds the actions and answers through a fresh `ApprovalReceiver` intent; no shade, no turn from the background | `ui:approval_from_notification` (the shade's Allow once and Deny, tap → Inbox) |
| J5 Inbox approval | not (only the empty Inbox: `ui:inbox_empty_after_answer`) | `ui:approval_always_and_revoke` (badge, Inbox card), `ui:approval_from_notification` |
| J6 `/files` ls/find/grep | partly: grep (`ui:new_conversation_isolated`) | `ui:files_search` |
| J7 `/shared` folder | partly: `all/saf` (core and provider, no picker or Folders page) | `ui:shared_folder` |
| J8 web_fetch HTML | not on the emulator (`all/html` converts directly; desktop `web_fetch.rs`) | `ui:web_fetch_html` |
| J9 Attachments | not on the emulator (`all/images` prepares images directly) | `ui:attachments_pick_and_send` |
| J10 render_ui, pin, actions | fully: `ui:render_ui_inline_and_pin`, `ui:home_action_starts_turn` | same |
| J11 Link card | partly: `all/device` `open_builds_view_intent` (the intent only) | `ui:surface_link` |
| J12 Share | partly: `all/device` `share_builds_chooser`, `background_posts_notification` (no turn, no card) | `ui:share_text` |
| J13 Agent notification | partly: `all/device` `notify_opens_conversation` (the intent only) | `ui:notify_opens_conversation` |
| J14 Conversations | partly: new and switch (`ui:new_conversation_isolated`) | `ui:new_conversation_isolated`, `ui:conversations_manage` |
| J15 Failed run, Retry | not (desktop `retry.rs` only) | `ui:failed_run_retry` (conversation Retry); the Inbox notice of a crashed run stays desktop-only (`retry.rs`) |
| J16 Instructions | partly: saved only (`ui:instructions_saved`) | `ui:instructions_saved`, `ui:instructions_reach_model` |
| J17 Budgets, permissions, activity | partly: `ui:budget_roundtrip`, `ui:activity_lists_answer` | plus `ui:approval_always_and_revoke` (Permissions), `ui:budget_counts_requests` |
| J18 Export and restore | partly: `all/restore` `export_inspect_restore` (core and the restore screen with a debug passphrase; no Backup page or pickers) | `ui:export_restore` (and `all/restore`) |
| J19 Killed mid-turn | fully (native): `all/lifecycle` `kill_resume_via_alarm` | same |
| J20 User Stop | not (`--after-terminate` only records the exit reason) | `all/lifecycle` `user_stop_pauses` |

### Run notes

- Taps go to accessibility nodes the driver finds by label. Two run.cloud quirks are handled in
  the script: a dialog window reports its own size as the screen (taps are normalized to the
  display size read at launch), and the native restore screen reports bounds under its action
  bar (it is driven by keyboard focus, `focus`/`key`, instead of taps).
- A drive that waits while the app is in the background can meet Android's cached-app freezer
  (`ActivityManager: freezing … app.pidroid.debug`); an approval notification was once missing
  from the shade that way. A rerun passed.

### Not automated on run.cloud (owner's Pixel checklist, `ui/android/README.md`)

- A real-key turn (items 8, 26), StrongBox and the device build (1, 9), Doze, reboot and the Task
  Manager's own Stop button (2–4, 11): no real key or adb on run.cloud.
- Notification actions on a **locked** device (the unlock prompt) and the lock-screen text (25):
  the emulator has no lock set, so the shade test covers the unlocked path only.
- A share or link answered from the lock screen (28): needs a locked device.
- A HEIC straight from the photo picker (33): run.cloud's `upload-media` takes JPEG, PNG and MP4
  only, so the journey picks its HEIC through the document picker; a camera HEIC/AVIF and a 50 MP
  HEIC stay on the Pixel.
- Process death while a picker is up (21) and rotation during a restore (13).
- An Inbox `RunFailed` notice from a crashed run: needs four runtime crashes mid-stream; covered on
  the desktop by `core/pidroid-core/tests/retry.rs` (and the Retry button by widget tests).
