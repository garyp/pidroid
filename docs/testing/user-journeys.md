# PiDroid v2 user journeys (Phase 1, as built)

The happy-path journeys a user takes through the app at the end of plan 1d, and the emulator
test that walks each one end to end. A journey test drives the real UI on a run.cloud Android
emulator (API 36) against the real Rust core, the real JS runtime (Pi Durable 1.6.1 on QuickJS),
the real isolated converter and the real Android host. Only the model and the external web are
mocked, by the debug build's in-app server on `127.0.0.1:18080` (Rust, in the core:
`core/test-support/src/mock_provider.rs`, shared with the Rust tests; the debug core
rewrites the provider's origin, `http://page.test`, `http://example.com` and
`http://www.example.com` to it).

Sources: `ui/android/README.md`, the plans and rulings in `docs/superpowers/plans/` (1c, 1d), spec
§7.1, §7.3, §7.4 and §7.6 (`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`),
and the UI code in `ui/lib/`.

## How the journeys run

- **`ui` suite** (`scripts/emulator-selftest.sh ui`): `ui/integration_test/app_test.dart`, the
  app's own widget tree on the real core, one fresh data directory per emulator, tests in order.
  Each test sets up what it needs itself, so any subset runs (`UI_ONLY=<test>,<test>`) and the run
  splits over emulators (below). The setup is `ensureKey` (journey row A's key and the default model
  J1 picks, set through the gateway; every test but `set_key_boots` and the post-restore
  continuation runs it first), `ensureConversation` (a titled conversation: `Other conversation`
  for J20, `Garden plans` for `export_restore`), `ensureInstructions` and `ensureLanProvider`
  (`export_restore`), and a request count of its own (`budget_limit_and_count` sends two turns and
  expects the day's count to rise by two). The exceptions are **chains** (`ui/integration_test/shards.txt`),
  tests that read what the one before made, which run whole and in order:
  - `core`: `set_key_boots`, `approval_inline_allow_once`, `render_ui_inline_and_pin`,
    `home_action_starts_turn`, `new_conversation_isolated`, `conversations_manage` (the conversation
    list: J1's `hello`, the surface and its Home action in it, the `pidroid-grep please`
    conversation; `new_conversation_isolated` counts the list's rows);
  - `markdown`: `prompt_template_use`, `conversation_save_markdown` (saves the conversation the first
    leaves shown);
  - `sign_in`: `sign_in_openrouter`, `sign_in_chatgpt`, `sign_out_both` (opens the two conversations);
  - `calendar`: `calendar_turn_on_in_settings` (J51: the permissions off), `calendar_day_with_picker`
    (J52: grants them, seeds, answers the card), `calendar_search_and_event` (J53: under J52's grant);
  - `plan`: `extension_command_dialog`, `slot_tap_on_action` (J64 leaves the plan widget J65 taps).
  Two tests end the process: `export_restore` in the restore, so it is the last test of any run, and
  `extension_command_dialog`, whose driver stops the app and opens it again. Each writes the counts so far and its
  name to a pending file first (`handOver`); the next start runs that test's continuation (`pidroidTest`'s
  `resumed`) and then the tests after it.
  **Shards** (`UI_SHARDS=<n>`, default 3): the run without `UI_ONLY` packs the chains and the other
  tests into n shards by the seconds recorded in `shards.txt` (longest first onto the least loaded
  shard), builds the APK for each shard (one at a time behind the flock: the APK path and Gradle
  project are shared) and runs each shard on its own emulator at once. It fails if any shard fails or the
  passed counts do not add up to every test of `app_test.dart`; the card table (W16) is written
  from the shards' lines together; each shard's lines are in `$UI_LOG_DIR/shard-<k>.out` (the test
  lines) and `.err` (the run's notes), and on the terminal prefixed `[s<k>]`; `durations.txt` there
  lists the seconds each test took, to refresh `shards.txt`. `UI_SHARDS=1` is one emulator, as before.
  The mock model is scripted by markers in the user's message:
  - `pidroid-call:<tool> <json>`: the model calls any tool; the next answer is
    `Tool result: <what the tool returned>` (or `Tool error: …`), so the test sees the tool's real
    output (folded to one line, Markdown marks dropped).
  - `pidroid-probe:<needle>`: `Probe found` when the request carries `<needle>` outside the
    user's message (the system prompt).
  - `pidroid-probe-user:<needle>`: `Probe found` when the user's message carries `<needle>`
    (which ends at the first whitespace after the marker) outside the marker itself, that is, in what the turn added to the typed text (an invoked
    skill's block, J28).
  - `pidroid-attach-echo`: lists the images the request carries (type and pixel size read from
    their bytes) and the attachment paths its text names.
  - `pidroid-fail-runs:<token>`: the first 4 requests (one run and Durable's 3 retries) get 500.
  - the plan 1c/1d markers `pidroid-tool-write`, `pidroid-render-ui`, `pidroid-grep`.

  A surface's action turn reaches the model as `<ui_action>{json}</ui_action>`, where a marker's
  quotes are escaped: for such a turn the mock reads the markers from the frame's
  `action.userMessage`, so a surface button whose event carries
  `userMessage = "pidroid-call:<tool> <json>"` scripts the answer to its tap.

  The test web server serves `/page/article.html` and redirects `/page/moved.html` there
  (`302 Found`, the mock's `redirect`), `/page/lan.html` to the mock's loopback address and
  `/page/sub.html` to `http://www.example.com/page/article.html`. One debug hook drops a model: the test channel's
  `debugCall configureModelUnchecked` sets a conversation's stored model to an id pi-ai does not
  list, as a model pi-ai later dropped would be. Another, `debugCall seedSkill`, writes a skill
  to `/files/skills/<dir>/SKILL.md`, approves it as the review screen will and waits until
  Settings lists it as on (J28). The test channel's `download` also takes `base64` content (J29's
  skill archive, which the test builds as a stored zip). Its `seedCalendar` writes the debug build's test calendars
  (`CalendarSeeder`: `PiDroid Test Work`, `Personal` and the hidden `Hidden`, account `pidroid-test`; J52).
- **Navigation.** The app bar's hamburger (tooltip `Open navigation menu`, with the approvals
  badge) opens the drawer: Home, Inbox, Chat, Settings, **New conversation**, the search field
  and the conversations. The tests go everywhere through it (`goTo`).
- **Drives.** What only the device's own UI can do (the system photo and document pickers, the
  folder and save pickers, the notification shade, Home, Back, the keyboard, the restore screen)
  the test asks the run's driver for: it logs `DRIVE <n> <commands>`, and the script runs them
  through the runcloud CLI (`press-button`, `swipe`, `tap` on an accessibility node found by its
  label, `type-text`, `upload-media`, `launch-app`, `terminate-app`, `open-url`, and `permissions grant` for
  `grant <service>`, e.g. `grant calendar` before J52 seeds the test calendars). The test then
  waits for the effect; while another app or the shade is in front no Flutter frame comes, so
  those waits read the core's streams instead of pumping. A `DRIVE-FAIL` fails the run.
- **Native suites** (`scripts/emulator-selftest.sh all`): `SelfTest.kt`, used only where the
  journey is an Android-side event the Flutter test cannot outlive (a process kill, a force stop).

Components: **UI** (Flutter, `ui/lib`), **frb** (flutter_rust_bridge, `crate::ui::api`), **core**
(Rust: `App`, broker/policy/grants, egress, VFS, budgets, surfaces), **JS** (Durable harness and
the core modules in `runtime-js/src/core`, the built-ins in `runtime-js/src/builtins`), **mock** (model, test web pages), **Android**
(Kotlin: pickers and `HostChannel`, `AskNotifier`/`ApprovalReceiver`, `DeviceProvider`,
`SafTrees`/`SafFs`, `ConvertService` and `PlatformImages`, `AgentService`/`Waker`/`UserStop`,
`RestoreActivity`).

## Journeys

### J1. First run: set up a provider

- **Preconditions:** fresh install (debug build), no provider set up. **A** is the harness's first journey row
  (plan 2g Decision 12, spec C21: `PIDROID_JOURNEY_A`, default `ant-ling`; `journeyRows` in `app_test.dart`).
- **Steps:** open the app; the drawer → Chat says what is missing; the drawer → Settings → Providers → **A** →
  `API key` `test-key` → Save key; Settings → Diagnostics; back in Chat, send a message (the first send of the new
  conversation); in the required picker pick an **A** model and a level, with `Also make this the default` on;
  Continue.
- **Expected:** Chat shows `Add a model provider to start chatting.` and `Add a provider`; after Save key,
  `Key saved.`; Diagnostics shows `running` within 20 s; the send opens the required picker with
  `No default model yet. Choose a model for this conversation.` and the switch `Also make this the default`, on;
  after Continue the message is answered (the mock's answer holds `Hello there.`) and the picked **A** model is the
  stored default (no Settings detour).
- **Crosses:** UI → frb → core (sealed secret store, Keystore-wrapped key file, the provider table) → JS boot →
  the mock model through **A**'s API.

### J2. Chat a turn and get an answer

- **Preconditions:** key set (J1).
- **Steps:** type a message in the composer; Send.
- **Expected:** the user bubble, then the streamed answer (`Hello there.`) in the conversation.
- **Crosses:** UI composer → frb `submit` → core egress (model budget, `model:` grant) → JS
  Durable turn → mock model → back through the conversation watch.

### J3. Approval-gated tool from the chat card: Allow once, Always, Deny

- **Preconditions:** key set; no grant for the path.
- **Steps:** a turn whose model calls `write` on a `/files` path; the trusted approval card shows
  inline under the tool row: one line (`write wants to …`, the tool's name as code), one duration
  choice (**Once**, **1 hour**, **Always**; Once preselected) that applies to whichever Allow is
  tapped (and to Deny only when picked on the card; otherwise Deny is Once), then **Deny** and
  **Allow**. Answer **Allow** (Once), or **Always** then **Allow**, or
  **Deny**. After Always, the same write again; then Settings → Permissions → **Revoke**; then
  the write once more.
- **Expected:** Allow once: the write runs once and the answer follows. Always: the next same
  write runs without a card; Permissions lists the grant (target the path); after Revoke it asks
  again. Deny: the tool row turns Failed, the model gets an error, and a later `read` of the path
  fails (nothing was written).
- **Walked by:** Allow once `ui:approval_inline_allow_once`; Always and Revoke
  `ui:approval_always_and_revoke`; Deny on a write card `ui:shared_folder` (since the journey audit of 2026-12-07; the later
  `read` is the VFS's, desktop `vfs.rs`).
- **Crosses:** UI (trusted `ApprovalCard`) → frb → core broker (pending approvals in
  `policy.db`, grants, `fs:/files:write`) → JS (`approvals`, Durable park/resume, upstream
  `write`) → VFS.

### J4. Approval from a notification: Allow once, tap to the Inbox

- **Preconditions:** key set; a turn parked on a write approval; the app goes to the background.
- **Steps:** press Home; pull down the shade; **Allow once**; then a second write: tap the
  notification itself; reopen the app.
- **Expected:** the notification "PiDroid asks: write" appears only in the background; Allow once
  runs the write and the turn finishes while the app is in the background; tapping the notification
  opens the Inbox (the app bar reads `Inbox`, the drawer marks it) with the card, where Allow
  answers it.
- **Not on the device:** **Deny** and (a web page request) **Allow site for 1 hour** (owner answers
  A3 and 2026-12-02) go through the same receiver; each action's answer is pinned by the JVM test
  `ApprovalActionTest` (action to `allow` and scope `once` / `site-1h`; a deny never grants the
  site), and what a deny or a site grant does is covered by the desktop approval and `web_fetch`
  tests.
- **Crosses:** core (`HostBridge.showAsks`) → Android `AskNotifier` (posting,
  `PendingIntent`s needing unlock) → `ApprovalReceiver` → core `answer` → JS resume → UI on return.

### J5. Approval from the Inbox

- **Preconditions:** a pending approval.
- **Steps:** the app bar's hamburger shows a badge with the count (the drawer's Inbox too); the
  drawer → Inbox; tap the conversation row at the top of the card; the drawer → Inbox; **Allow**
  the card.
- **Expected:** the badge shows `1`; the card in the Inbox, its first row the conversation's title,
  which opens Chat on that conversation with the card in it; after Allow `Nothing needs you.` and
  the conversation continues.
- **Crosses:** UI Inbox → frb `watch_inbox`/`answer_approval` → core broker → JS.

### J6. Read and search files in `/files`

- **Not walked as its own journey since the journey audit of 2026-12-07:** `grep` in `ui:new_conversation_isolated`, `ls`
  and `grep` of a shared folder in `ui:shared_folder`; `ls`/`find`/`grep` in desktop `fs_search.rs`.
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
  card reads `web_fetch wants to open a page on page.test` (`web_fetch` as code, the host bold),
  shows the URL once, and offers **Once** / **1 hour** / **Always** (1 hour preselected on a page
  card, for Allow; a plain Deny stays Once) and **Deny**, **Allow page**, **Allow site** (no **Allow site and subdomains**: `.test`
  is not a registrable domain); pick **Once**, then **Allow page**.
- **Expected:** the answer carries the page as text (`HTTP 200 …`, the heading, the paragraph,
  the list) and none of its script or style text; no grant is left (Once).
- **Crosses:** JS (`web-fetch` built-in) → core egress (grant, SSRF filter, origin rewrite to the
  local server) → Android `ConvertService` (isolated process, html2text) → JS → mock model.

### J8b. Allow a whole site; a same-site redirect

- **Walked by:** only the site grant, in `ui:web_fetch_html` after J23 (`moved.html`: **1 hour**, **Allow site**;
  no second card, and the next fetch of it asks nothing; the redirect's target already holds J23's page grant, so
  this does not prove the site grant covers the hop). The page-only hop card and the
  local-network card are desktop and widget tests since the journey audit of 2026-12-07 (Coverage).
- **Preconditions:** no grant for `http://page.test`.
- **Steps:** a turn whose model calls `web_fetch` on `http://page.test/page/moved.html` (a `302`
  to `/page/article.html`); the card shows `Site options allow any request, not just this page.`
  and no **Allow site and subdomains**; **Once**, then **Allow page**, and the same on the hop's
  card. Then, with the grants revoked, the same fetch: **1 hour**, then **Allow site**. Then a
  `web_fetch` of `http://page.test/page/lan.html` (a `302` to
  `http://127.0.0.1:18080/page/article.html`, the mock by its loopback address): **Allow once**
  on its card.
- **Expected:** with the page answer, the redirect raises a second card for `…/article.html` in
  the chat (Allow page, then the answer carries `heron`), and the Inbox stays empty. With the
  site answer (1 hour), the redirect is followed with no second card. The redirect to 127.0.0.1
  (another origin, at a private address) asks on a local-network card, even with the site grant:
  it reads `web_fetch wants to open a page on a device on your local network: 127.0.0.1:18080`
  and offers only **Deny** and **Allow once** (no duration, no page or site); Allow once fetches
  the article (`heron`).
- **Crosses:** UI (`ApprovalCard`, `answer_approval(…, site)`) → core broker (`AllowSite`: a
  `net:<origin>` grant; the local-network approval) → egress (manual redirects: the hop's
  `Location` returned, a private target pinned) → JS `web_fetch` hop loop → Durable tool park
  → mock web server.

### J8c. Allow a site and its subdomains; a redirect to a subdomain

- **Not walked on the emulator since the journey audit of 2026-12-07:** desktop `subdomain_grant_*` and widget tests
  (Coverage).
- **Preconditions:** no grant for `example.com` (fresh install). `.test` is not in the Public
  Suffix List, so this journey uses `example.com`, a registrable domain, which the debug core
  sends to the mock.
- **Steps:** a turn whose model calls `web_fetch` on `http://example.com/page/sub.html` (a `302`
  to `http://www.example.com/page/article.html`); the card; **1 hour**, then **Allow site and
  subdomains**.
- **Expected:** the card reads `web_fetch wants to open a page on example.com`, shows the URL
  once and offers **Allow site and subdomains** (its hint: `"And subdomains" covers all of
  example.com.`); after it the answer carries `heron` and no second card shows: the grant covers
  the hop to `www.example.com`.
- **Crosses:** UI (`ApprovalCard`, `UiReach.siteAndSubdomains`) → frb `answer_approval` → core
  broker (`AllowSubdomains`, a `Target::Subdomains` grant bounded by the PSL, `psl` 2.1.270) →
  egress (the hop checked against the grant; origin rewrite to the mock) → JS `web_fetch` hop
  loop → mock web server.

### J9. Attach a photo and a file in the composer

- **Preconditions:** a JPEG photo in the gallery; a text file in Downloads (a file from PiDroid's
  own providers is refused: F2).
- **Steps:** Attach → Photos and videos (the system photo picker: pick the photo, Done);
  Attach → Files (the document picker: the text file); two chips; Send.
- **Expected:** the chips show the names; after Send the chips clear and the model gets a JPEG
  image (prepared in the isolated converter) and the text file's `/inbox/attachments/` path.
  A HEIC (decoded by the platform's media service) is prepared directly by the native `images`
  suite (`image_heif_avif`, the 12 MP HEIC) and `PlatformImagesTest.kt`; the picker pick of a
  HEIC left the journey in the audit of 2026-12-07.
- **Crosses:** UI → Android pickers (`PickMultipleVisualMedia`, `OpenMultipleDocuments`) →
  `Attachments` staging → frb `import_attachment` → core `/inbox` → JS `attachments` built-in
  (`fitImage`) → core image prepare → Android `PlatformImages` (`MediaMetadataRetriever`) and
  `ConvertService` → mock model.

### J10. `render_ui` surface: inline, action, pin to Home, action from Home, a checklist, an update in place

- **Steps:** a turn whose model calls `render_ui`; the surface draws inline; **Pin to Home**;
  Home shows it; tap its button on Home. (J10b, not walked on the emulator since the journey audit of 2026-12-07: widget
  tests `inline_surface_state_survives_rows_below`, `long_user_message_scrolls_the_feed`) In a new
  conversation, a surface with a bound
  `CheckBox("Milk", $/milk)`; tap `Milk`; send `hello`; then send a 200-line message and drag
  the feed on it. (J10c) In a new conversation, a `tracker` surface whose **Add task** event
  answers with a `render_ui` update of the same surface; pin it; tap **Add task** on Home.
- **Expected:** the surface inline and on Home; the action becomes a turn marked `Action`
  (`Action: sign_in`) in its conversation. (J10b) The box checks, and stays checked after the
  next answer; the long message has no scroll box of its own: the drag moves the feed. (J10c)
  `render_ui` updates any surface in place: Home's pinned copy and the chat's one tracker both
  show the new task, and the update's row reads `Updated "tracker" above`. After the pin the
  chat row shows a disabled `Pinned to Home` (also after reopening the conversation); unpinning
  on Home turns it back into `Pin to Home`.
- **Crosses:** JS (`a2ui` built-in, `@a2ui/agent` compile, the canvas rebuilt from the
  conversation's earlier renders) → core (surfaces store, size limits, `surface_apply` to the
  pinned copies) → UI (`a2ui_flutter`, PiDroid catalog, `surfaceTracks`) → frb
  `submit_ui_message` → JS.

### J10c. Update a surface in place, in the chat and on Home

- **Preconditions:** key set; a new conversation.
- **Steps:** a turn whose model calls `render_ui` with a `tracker` surface (a title, a `List`
  over `$/tasks` holding `First`, and an **Add task** button whose `Event("add_task", userMessage=…)`
  carries `pidroid-call:render_ui {"ui":"<a2ui>…surface(\"tracker\", update=true)…$/tasks/1 = {\"title\": \"Second\"}…</a2ui>"}`);
  **Pin to Home**; the drawer → Home; tap **Add task** on the pinned copy.
- **Expected:** the action's turn answers with the update (`Tool result: Updated in place:
  tracker. Pinned copies on Home updated: 1.`); Home shows `Second`; the conversation still has
  one tracker surface, now showing `Second`, an `Updated "tracker" above` row under the update's
  call, and no `Replaced below`.
- **Crosses:** UI Home (`SurfaceView`, the action with its `userMessage`) → frb
  `submit_ui_message` → JS (`uiTurn`, the `<ui_action>` frame) → mock model (the marker from
  `action.userMessage`) → JS `render_ui` (canvas state rebuilt, `updateDataModel`) → core
  `surface_apply` (the pinned copy, `SurfaceStore::apply_messages`) → UI (Home watch, the chat's
  `surfaceTracks`).

### J11. Open a link from a surface (link card)

- **Steps:** a surface whose button calls `openUrl("tel:5550100")`; tap it; the trusted link card
  (in a dialog) shows the exact URI; **Allow** (Once).
- **Expected:** Allow opens the phone app with the number; Back to PiDroid. Deny (nothing opens,
  the same link asks again) is desktop `open_url.rs` `deny_opens_nothing_and_asks_again` since
  the journey audit of 2026-12-07.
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

- **Steps:** the drawer → **New conversation**; a turn; the drawer again; long press a row →
  **Pin**; long press → **Rename**; open the row; system Back with the drawer open, then again;
  the drawer → **Chats**, and type in the full-screen list's search field: a title word, then a word that only
  an earlier reply holds; open that row.
- **Expected:** each conversation shows only its own entries; the renamed title in the drawer and
  the app bar; the pinned row first with its pin icon; the list's search shows title matches at once, then the
  conversations that match in their messages only, with the newest matching message and, when more than one
  matches, a line that opens to the others, each opening its message (a title match with matching messages has that
  line too, counting them all); system Back
  closes an open drawer first, then goes from Chat to Home, never out of the app.
- **Crosses:** UI → frb (`new_conversation`, `open_conversation`, `set_conversation_meta`,
  `watch_conversations`, `search_conversations`, `search_conversation`) → core → JS (`conversation-meta`, `pidroid:conversations`,
  Durable conversations).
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

- **Steps:** Permissions (J3) and Activity in `ui:approval_always_and_revoke`; at the end of the suite,
  Settings → Budgets: set the requests limit to 500, Save, reopen (`ui:budget_limit_and_count`).
- **Expected:** Permissions lists and revokes grants; Activity lists `ApprovalAnswered`; the limit
  survives; `Requests: <n> of 500` counts the day's model requests (at least 20; the line is logged as
  `INFO budget_limit_and_count`).
- **Crosses:** UI → frb → core (`ModelBudget`, grants, audit log in `policy.db`).

### J18. Export and restore

- **Steps:** Settings → Backup → **Export…**; the system save picker (a folder, Save); passphrase
  twice, **Include API keys and sign-ins** ticked; Export. Change something (the instructions). **Restore…** → Restore; the system file
  picker (the backup); the restore screen: passphrase, **Check backup**, **Replace all
  data**.
- **Expected:** `Saved: <n> files, <size>` and the file in the folder; the app closes, the restore
  screen runs in `:restore`, and the app comes back running (the key kept) with the backup's data
  (the old instructions, the renamed conversation). Untick **Files** on the restore screen first: a file made after the export is still there. Which keys a restore adds and keeps is desktop `export.rs`.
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

### J21. Drawer navigation

- **Not walked as its own journey since the journey audit of 2026-12-07:** every journey navigates through the drawer
  (`goTo`), `ui:conversations_manage` opens rows and checks titles; widget tests in `shell_test.dart`.
- **Preconditions:** key set; several conversations (earlier journeys).
- **Steps:** the hamburger → Home, Inbox, Settings, Chat in turn; the drawer again; open a
  conversation's row.
- **Expected:** the app bar reads the destination (on Chat, the conversation's title); the
  drawer lists every conversation Rust lists; the row opens its conversation with its own
  entries.
- **Crosses:** UI (`ShellDrawer`, `NavigationDrawer`) → frb `watch_conversations`,
  `open_conversation` → core → JS.

### J22. Model picker, status row and the default model

- **Preconditions:** key set for **A**; the default J1 stored (**A**'s first listed model). No model id is fixed:
  the journeys take **A**'s models from `models()` (C21: no provider is special).
- **Steps:** in a new conversation, tap the status row's model segment (J63; it reads `Choose model` before the
  conversation reports its model); the sheet
  `Choose model` groups the models by provider; search for **A**'s second model, pick it, then its last thinking
  level; send a probe for its id. (Not walked since the journey audit of 2026-12-07: a conversation whose model pi-ai no
  longer lists, debug hook; Send; pick the same **A** model. Desktop `models.rs` and `model_picker_test.dart`.)
  Then Settings → **Default model** → another **A** model and its last level; a new
  conversation.
- **Expected:** the sheet shows **A**'s name as a group header; the segment reads
  `<model> · thinking <level>` with the badge `<A name>` before it; the probe is found in the request; after the
  answer the segment ends `/ <the model's context window>`. The unlisted model never falls back: Send opens the
  required picker with Rust's reason (`This conversation's model is no longer available; choose another`); after
  a pick and **Continue** the message is sent. Settings showed `<A name> · <J1's model>` (the chat pickers changed
  only their conversations); after the pick it shows the new model and level, and the new conversation's request
  names its id.
- **Crosses:** UI (`UiSlotRow` with the `status-line` built-in's segment, the model sheets, `withModelPick`,
  `DefaultAgentTiles`) → frb
  (`models`, `configure_conversation`, `set_default_agent`, `watch_live`) → core (`policy.db`
  settings row, `model_unavailable`) → JS (pi-ai models, Durable `Conversation.configure`) → mock
  model.

### J23. Permission request, then fetch

- **Walked by:** `ui:web_fetch_html`, after J8 (since the journey audit of 2026-12-07).
- **Preconditions:** no grant for `http://page.test` (J8's **Allow page** was Once).
- **Steps:** a turn whose model calls `request_grant` for `net` on
  `http://page.test/page/article.html` with a reason; the card's **Always** (a `request_grant`
  card takes no Once), then **Allow page**; then a `web_fetch` of that page.
- **Expected:** `Tool result: The user answered. Retry the original call. If they allowed only
  that page, it and the pages below it are allowed; other URLs still need approval.`; the row reads `Permission request` and shows
  `Asked for net:http://page.test`, not its raw JSON; the fetch answers (`heron`) with no card.
- **Crosses:** JS (`request-grant` built-in) → core broker (page grant) → UI card → egress →
  mock web server.

### J24. A codemode script asks on the card

- **Preconditions:** key set; no grant for the path.
- **Steps:** a turn whose model calls `codemode` with a script that `write`s
  `/files/codemode-j24.md` and returns `written`; the card's **Allow** (Once).
- **Expected:** the card shows the path, under the script's own row (`Run script`), not in the
  Inbox; after Allow the script goes on and the answer reads `Script completed` with `written`;
  the Inbox stays empty (`Nothing needs you.`).
- **Crosses:** JS (Durable's `codemode`, the `CodemodeRemote` adapter) → core (`CodemodeHost`, a
  fresh isolated `CodemodeService` process per script, the broker filing the nested call's card)
  → UI (the card under the row) → core answer → the script's VM.

### J25. A script waiting on you lets PiDroid stop, then resumes

- **Steps:** a turn whose model calls `codemode` with a script that counts once (`debug_count`),
  then `write`s `/files/r.md` (a card); the UI is detached (Home). Later the process is killed and
  started again without opening the app; the user answers **Allow once** (the notification
  action's path).
- **Expected:** within 60 s of the card the service has stopped, the wakelock is released and the
  agent is suspended (owner answer 2: fully pause). After the restart and the answer the replayed
  script completes (`Script completed`, no divergence), `debug_count` ran once in all, and the
  answer comes within 90 s of the restart.
- **Crosses:** JS (`isWaitingOnUser`, the wake report) → core (clean suspend at once, before the service stops,
  `Agent::close`) → Android (`AgentService`, `Waker`) → a process kill → core boot → Durable's
  codemode journal (replay) → the card's stored answer.

### J26. An extension's plain fetch asks on the card

- **Preconditions:** no grant for `http://page.test`.
- **Steps:** a script copies the shipped example `/resources/examples/extensions/fetch-page`
  (plain `fetch` with the call's signal and `pidroid:html`; no approval code, no declared
  capability) to `/workspace/ext-drafts/fetch-page`; `propose_extension`; Inbox → **Install**;
  then a turn whose model calls `fetch_page` on `http://page.test/page/article.html`; **Once**, then
  **Allow page**.
- **Expected:** the install card reads `Install fetch-page 1.0.0?` and `Tests: passed: 1 test …`;
  the request asks on the call's card in the chat (`article.html`); the answer holds `HTTP 200` and the page's
  text (`heron waits by the river`); the Inbox stays empty. A redirect's hop card is desktop
  `ext_web_fetch_copy.rs` since the journey audit of 2026-12-07. The card also shows in the
  conversation, under `propose_extension` (whose result reads `The user reviews it in this
  conversation or the Inbox`): one taller than the screen opens at its title and capabilities, stays
  there while the reply arrives, and is scrolled down to its buttons
  (`review_card_in_chat_test.dart`). After **Install** the conversation reads `You installed
  fetch-page 1.0.0.` (`You updated <name> to <version>.` for an update) and the assistant is told on
  its next turn (desktop `ext_propose.rs`, as is what Dismiss and a failed or withdrawn proposal
  tell it).
- **Crosses:** JS (`extension-install`, the extension's `fetch` shim naming its call) → core
  (snapshot, sandbox tests, install, egress following the redirect, the broker filing each card)
  → UI (Inbox install card, chat cards) → mock web server → `pidroid:html` (the isolated
  converter).

### J27. An expanded tool row shows the whole call

- **Not walked on the emulator since the journey audit of 2026-12-07:** `conversation_test.dart`
  `expanded_row_shows_full_name_and_args`.
- **Preconditions:** key set.
- **Steps:** a turn whose model calls `read` on `/resources/skills/a2ui/SKILL.md`; the row's
  **Show output**.
- **Expected:** no card (`/resources` is readable); expanded, the row shows the call one
  argument per line (`path: /resources/skills/a2ui/SKILL.md`), the output and the facts line,
  and none of PiDroid's internals (no `_pidroid`). Thinking rows (collapsed, above their answer)
  are not walked on the emulator: the mock sends no thinking blocks, so they stay covered by the
  desktop test `thinking_shows_in_feed` (`core/pidroid-core/tests/ui_conversation.rs`) and the
  widget tests.
- **Crosses:** JS (upstream `read`, the row's view) → core VFS (`/resources`) → frb conversation
  watch → UI (`ToolRow`, `argsLines`, `detailsFacts`).

### J28. Use a skill from the composer

- **Preconditions:** the earlier journeys' data dir; a reviewed skill `j28-notes` (body
  `Keep the notes short. J28-BODY-MARKER`) seeded through the debug channel (`seedSkill`).
- **Steps:** the composer's `/` button (**Prompts and skills**) → the sheet's `Skills` section →
  `j28-notes`; type `pidroid-probe-user:J28-BODY-MARKER`; Send.
- **Expected:** the composer shows the chip `Skill: j28-notes` until Send; the transcript's user
  row shows the chip `Skill: j28-notes` and the typed text, and not the body; the mock answers
  `Probe found` (the body's marker is in the request's user message outside the typed text:
  upstream's `<skill name location>` block came first); the Inbox stays empty.
- **Crosses:** UI (composer picker and chip, the user row's chip) → frb `submit(…, skill)` → core
  (`Skills::check_invocable`: on, and at most 128 KiB) → JS (`skills_check`'s hashed text,
  `skillBlock`, the `pidroid.user-input` entry) → mock → JS feed (`skill`, typed text) → core
  conversation watch → UI.

### J29. Import a skill, review it, and the agent sees it

- **Preconditions:** the J28 data dir; `j29-skill.zip` (one folder `j29-checklist/` with a
  `SKILL.md`: `name: j29-checklist`, `description: Journey 29 checklist.`, body
  `Check every item.`) in the shared Downloads, put there through the debug channel.
- **Steps:** Settings → Skills → **Import**; in the document picker Show roots → Downloads →
  `j29-skill.zip`; the review screen shows `j29-checklist` and the `SKILL.md` text; **Turn on**.
  In a new conversation `pidroid-probe:<name>j29-checklist`.
- **Expected:** after Turn on the row's chip is `On` and the probe answers `Probe found`. An edit
  through the agent's tools (`Probe missing`, `Changed since review`, the re-review) is desktop
  `skills.rs` and `skills_page_test.dart` since the journey audit of 2026-12-07.
- **Crosses:** host document picker → Kotlin staging → frb `import_skill` → core (`read_archive`:
  zip's `enclosed_name` and PiDroid's own path and size checks, staged in memory) → UI review
  screen → frb `approve_skill` (`replace_at`, read back, record) → JS (`skillsChanged` rescans: the
  watch excludes the hidden folder the import renames into place; `skills_check`) → mock (the prompt's `<available_skills>`); the agent's `edit` → broker
  card → VFS write → JS watch → `ui_skills` → core state `Changed` → UI.

### J30. The agent proposes a skill; added from the Inbox

- **Preconditions:** the J29 data dir.
- **Steps:** `pidroid-call:write` `/workspace/skill-drafts/j30-trip/SKILL.md` (`name: j30-trip`,
  `description: Journey 30 trip planner.`, body `Pack light.`; no card: the workspace) and
  `packing.md` beside it (`- passport`);
  `pidroid-call:propose_skill {"name": "j30-trip"}`; Inbox → `Add skill j30-trip?` → **Add**. In
  a new conversation `pidroid-probe:<name>j30-trip`; then Settings → Skills.
- **Expected:** the tool answers `Proposed skill j30-trip; the user reviews it in the Inbox.`;
  the card shows the `SKILL.md` text (in an agent frame inside the trusted card) and a diff of
  `packing.md` alone, `SKILL.md` not repeated in it; after Add the
  card is gone and the probe answers `Probe found`; Settings shows the row `On`. The needle is
  the opening tag and the name, as in J29.
- **Crosses:** JS (`propose_skill`: upstream's `validateName`, `fs:/workspace:read` declared on
  the draft) → core `skill_propose` (the draft read through the VFS under the call's lease,
  `SKILL_RULES`, Rust's frontmatter reader, the shared diff builder; staged in memory) → frb
  Inbox watch (`UiInbox.skills`) → UI (`SkillCard`) → frb `answer_skill_proposal` (`replace_at`,
  read back, record on) → JS (`skillsChanged`) → mock (the prompt's `<available_skills>`) →
  Settings → Skills.

### J31. An extension brings a skill

- **Preconditions:** the J30 data dir.
- **Steps:** `pidroid-call:codemode` copies the shipped example
  `/resources/examples/extensions/skill-pack/` (`package.json`, `index.ts`, `test.ts`,
  `skills/trip-notes/SKILL.md`; text only) to `/workspace/ext-drafts/skill-pack/` (no card: the
  workspace); `pidroid-call:propose_extension {"name": "skill-pack"}`; Inbox →
  `Install skill-pack 1.0.0?` → **Install**. In a new conversation
  `pidroid-probe:<location>/extensions/skill-pack/1.0.0/skills/trip-notes/SKILL.md`. Then
  Settings → Extensions → the delete icon on `skill-pack` → **Delete**.
- **Expected:** the card lists `trip-notes: Keep notes for a trip…` and `Installing adds these
  skills. Their files are in the changes above.`; after Install the card is gone and the probe answers
  `Probe found`. Reading the installed files (no card), the refused write (`CapabilityDenied`, no
  card) and the Skills row (`From extension skill-pack 1.0.0`, no Delete) are desktop `ext_skills.rs`
  and `skills_page_test.dart` since the journey audit of 2026-12-07. The mock searches the request as JSON text with `/` written
  as is, so the needle may hold a path. After **Delete** the extension's card is gone; what delete
  removes is desktop `ext_store.rs` and `ext_skills.rs`, the icons and the confirmation
  `extensions_page_test.dart`.
- **Crosses:** JS (`propose_extension`) → core `ext_propose` (`pi.skills` or `skills/` by the
  upstream package rules, the card's Skills list, the sandbox test) → UI (`ReviewCard`) → frb
  `answer_review` (install, record each skill shown in full as reviewed, activate,
  `skillsChanged`) → JS (`skills_extension_dirs`, the skill read at its installed path) → mock
  (the prompt's `<available_skills>`); the agent's `read`/`write` → broker
  (`fs:/extensions:read` allow, `fs:/extensions:write` deny) → Settings → Skills.

### J32. Add an MCP server and use its tools

- **Preconditions:** the J31 data dir. The debug core rewrites `http://mcp.test` to the in-app
  mock, whose `/mcp` answers as the Rust `McpTestServer` does (bearer `j32-token`, a session id,
  `tools/list` as SSE): `echo` (read-only) and `add_note` (no hints).
- **Steps:** Settings → MCP servers → **Add server**: `Name` `mocktest`, `Server URL`
  `http://mcp.test/mcp`, `Token (optional)` `j32-token`, `On my local network` on; **Save**. Open
  the server; turn on `Allow read-only tools without asking`. In a new conversation
  `pidroid-call:tool_search {"query":"mocktest notebook"}`, then
  `pidroid-call:mcp__mocktest__echo {"text":"J32-ECHO"}`, then
  `pidroid-call:mcp__mocktest__add_note {"text":"J32-NOTE"}` (Allow once).
- **Expected:** the tile shows `Connected · 2 tools`; the server view first shows `echo` as `Asks
  first (the server marks it read-only)` (every tool asks by default, Phase 4 W3 C1); after the
  toggle it shows `echo` as `Runs without asking (the server marks it read-only)` and `add_note` as
  `Asks first`. The echo is answered
  with no card, `Tool result:`, the untrusted-content frame, then `J32-ECHO` (every MCP result is framed, Phase 6a
  Task 8); the note's card shows `mocktest`, `add_note` and `{"text":"J32-NOTE"}`, and after Allow once the frame, then
  `Noted: J32-NOTE`; the token shows on no
  screen; the Inbox stays empty. That each call reached the server once and the token never
  reaches the model is desktop `mcp_http.rs` `token_reaches_server_never_js` since the journey audit of 2026-12-07.
- **Crosses:** UI (Settings → MCP servers) → frb `save_mcp_server` (the token sealed) → JS
  (pi-mcp, one extension per server) → egress (the configured endpoint, the bearer header added,
  the `initialize` and `tools/list` observer) → mock `/mcp`; frb `set_mcp_read_only_auto` (the
  digests pinned in `mcp.json`); the agent's `tool_search` loads the deferred tools;
  `tools/call` of a read-only tool runs, of another asks on the broker card → UI card → the call.

### J33. An MCP server that is down

- **Not walked on the emulator since the journey audit of 2026-12-07:** desktop `mcp_http.rs` and
  `mcp_servers_page_test.dart` (Coverage).
- **Preconditions:** the J32 data dir.
- **Steps:** Settings → MCP servers → **Add server**: `down` at `http://mcp.test/mcp-down` (the
  mock answers 503), `On my local network` on; **Save**. Inbox. A plain turn in a new
  conversation. Settings → MCP servers → `down` → **Delete** (confirm). Inbox → **Dismiss**.
- **Expected:** the tile shows `Not reachable:` (the reason beneath it, in an agent frame); the
  Inbox has `MCP server down is not reachable. See Settings › MCP servers.` (no reason on the
  card); the turn is answered `Hello there.`; after Delete the tile is gone; after Dismiss the
  Inbox is empty.
- **Crosses:** UI → frb `save_mcp_server` → JS (pi-mcp's connect fails) → core `mcp_status`
  (`failed`, the `McpUnreachable` notice) → frb watches (Settings, Inbox) → UI; the agent's turn
  with a failed server; frb `remove_mcp_server`.

### J34. Make a prompt and use it

- **Preconditions:** the J32 data dir.
- **Steps:** a new conversation; `pidroid-call:write {"path":"/files/prompts/j34.md","content":
  "---\ndescription: Journey 34 prompt\nargument-hint: <marker>\n---\n$1 (J34-EXPANDED)\n"}`; the
  write card, **Allow** Once. The composer's `/` button (**Prompts and skills**) → the sheet's
  `Prompts` section lists `j34` with `Journey 34 prompt` → `j34`; type
  `pidroid-probe-user:J34-EXPANDED`; Send.
- **Expected:** the answer `Tool result:` for the write; the composer shows the chip `Prompt: j34`
  until Send; the mock answers `Probe found` (the template's `(J34-EXPANDED)` is in the user
  message outside the typed marker); the user row shows the label `Prompt: j34` and
  `pidroid-probe-user:J34-EXPANDED (J34-EXPANDED)`.
- **Crosses:** JS (upstream `write`, the card) → core VFS (`/files/prompts`) → frb
  `prompt_templates` (the `prompt-templates` built-in, capped and cleaned) → UI (the `/` sheet's
  Prompts section in an agent frame, the chip) → frb `submit(…, template)` → JS (the template
  expanded, upstream's `$1`, the `pidroid.user-input` entry with `template`) → mock → core
  conversation watch → UI (the user row's label).

### J35. Save a conversation as Markdown

- **Preconditions:** the J34 data dir; Chat shows J34's conversation (it holds the `write` tool row).
- **Steps:** the app bar's **Conversation options** → **Save as Markdown…**; in the system save
  picker, Show roots → `PiDroid test docs` → **SAVE** (as J18's `export_restore`).
- **Expected:** the snackbar `Saved <name>` (`<title> <yyyy-mm-dd>.md`); the newest `.md` file in
  the test docs folder starts with `# ` and holds `` **Tool `write`** `` and `J34-EXPANDED`.
- **Crosses:** UI (the conversation menu) → frb `export_markdown` → JS (`exportMarkdown`, Durable's
  raw entries) → core (8 MiB re-check, file name, `<cache>/export/` staging) → Pigeon
  `pickSaveTarget` (`CreateDocument("text/markdown")`) → `copyToTarget` (`ExportFiles.staged`, the
  picked URI only) → the provider's document → UI (the snackbar).

### J36. Import a Pi package

- **Preconditions:** the J35 data dir; `j36-pack.tgz` in Downloads (the test channel's `download`, built by
  `storedTgz`): `package/package.json` `{"name":"@j36/pack","version":"1.0.0"}`,
  `package/skills/j36-skill/SKILL.md`, `package/prompts/j36-prompt.md`, `package/dist/index.js`,
  `package/extensions/x.ts`.
- **Steps:** Settings → Skills → **Import**; in the document picker, Show roots → Downloads → `j36-pack.tgz`.
  The review (**Import package**) → **Import** → **Done**. Back; a new conversation; the composer's `/` button
  (**Prompts and skills**).
- **Expected:** the review shows `@j36/pack 1.0.0` under `Import from`, the skill `j36-skill` with its
  `SKILL.md`, the prompt `j36-prompt` with its text, the line `This package also has extensions or themes.
  PiDroid imports only its skills and prompts.` and no `Skipped` section; after Import both items show
  `Imported` and the buttons are `Done`; Settings → Skills shows `j36-skill` with the chip `On`; the sheet's
  `Prompts` section lists `j36-prompt`.
- **Crosses:** UI (Skills page) → Pigeon document picker → frb `import_skill` (core `pi_package.rs`: gunzip, tar,
  `package.json`, conventional `skills/` and `prompts/`, the ignored parts) → UI (the package review, every
  package string in an agent frame) → frb `approve_package` (skills to `/files/skills` reviewed and on, the
  prompt to `/files/prompts` by a hard link, or `renameat2(RENAME_NOREPLACE)` where hard links are refused) → frb watches (Skills page) →
  frb `prompt_templates` → UI (the `/` sheet).

### J37. Add a second built-in key and pick its model

- **Preconditions:** the J36 data dir; **A** keyed (J1), the default an **A** model (J22). **B** is the harness's
  second journey row (`PIDROID_JOURNEY_B`, default `baseten`; `journeyRows`). The debug core sends every built-in
  origin and `http://llm.test` to the in-app mock, whose plain answer ends ` (auth <ok|none|wrong>)`: whether the
  request's own API header held `test-key`. J37 needs two shipped built-ins: with fewer it fails at once (no
  custom stand-in: it would hold the mock's origin J38's `lan` needs).
- **Steps:** Settings → Providers → **B** → `API key` `test-key` → Save key; a new conversation; tap the status row's
  model segment; search **B**'s name; pick **B**'s first listed model and its first level; close the sheet; send `hi`.
- **Expected:** `Key saved.`; the picker shows **B**'s group header; the answer holds `auth ok`; the model segment's
  provider is **B**'s name.
- **Crosses:** UI (`BuiltinProviderPage`, the model sheet, the status row) → frb `set_provider_key`, `models`,
  `configure_conversation` → core (sealed secrets, the registry's route and binding for **B**, egress's header
  slot) → JS (pi-ai, **B**'s API) → mock.

### J38. A keyless local provider

- **Preconditions:** the J37 data dir.
- **Steps:** read Settings → Budgets' `Requests:` count; Settings → Providers → **Add custom provider**: `Name`
  `lan`, `Base URL` `http://llm.test/v1`, On my local network on, Takes a key off; Save; **Fetch models**; tick
  `lan-a` and `lan-b`; **Add 2**. A new conversation; pick `lan-a` in the model segment's picker; send `hello lan`.
  Read Budgets again.
- **Expected:** `Provider saved.`; the fetch sheet lists `lan-a`, `lan-b` and `1 more not shown: id not supported`
  (the mock's `bad id`); `Added 2 models.`; the model segment's provider is `lan`; the answer holds `auth none`; the
  request count rose by at least 2 (the fetch and the turn, both metered through `lan`'s route, which exists from
  Save, C16).
- **Crosses:** UI (`CustomProviderPage`, `FetchModelsSheet`) → frb `save_custom_provider`,
  `fetch_provider_models`, `add_provider_models` → core (`providers.json`, the custom route and its local-network
  opening, the budget) → JS (`openai-completions`) → mock (`GET /v1/models`, the turn).
- **Afterwards:** `lan` stays for the rest of the suite: it needs no key, so after the restore `lan`
  is a usable provider that `export_restore`'s continuation finds running.

### J39. A provider loses its key: no fallback

- **Not walked on the emulator since the journey audit of 2026-12-07:** desktop and widget tests (Coverage).
- **Preconditions (when it ran):** J37's conversation on **B**, `lan` with two models.
- **Steps:** Settings → Providers → **B** → **Remove key** → **Remove**; open J37's conversation (`hi`) from the drawer; send; in the required picker pick an
  **A** model; Continue. Then Settings → Default model → `lan-a`; Settings → Providers → `lan` → **Delete
  provider** → **Delete**; the drawer's **New conversation**; pick an **A** model (`Also make this the default`
  on, so later journeys start from **A**); Continue.
- **Expected:** `Key removed.`; Send opens the required picker with `This conversation's provider has no key. Add
  one in Settings → Providers, or choose another model.` (never a silent fallback); after Continue the answer
  holds `auth ok`. The default tile reads `lan`; `Provider deleted.`; the new conversation's picker opens with
  `The default model's provider was removed; choose another`.
- **Crosses:** UI (`BuiltinProviderPage`, `withModelPick`, `newConversationWithPick`, `DefaultAgentTiles`) → frb
  `remove_provider_credential`, `delete_custom_provider`, `new_conversation` → core (the no-fallback checks,
  `model_unavailable` with its reason) → JS → mock.

### J40. Custom provider rules

- **Not walked on the emulator since the journey audit of 2026-12-07:** desktop and widget tests (Coverage).
- **Preconditions (when it ran):** no custom provider holds `http://llm.test`.
- **Steps:** Settings → Providers → **Add custom provider**: `rules`, `http://llm.test/v1`, On my local network
  off; Save. On my local network on; **Add model** `library/llava@q4`; Save. `Base URL`
  `https://<A's origin host>/v1`; Save. Then **Delete provider** → **Delete**.
- **Expected:** the first Save shows `A plain http URL needs On my local network` under the form; the second
  `Provider saved.` with the model row `library/llava@q4`; the third (On my local network still on, on a built-in's
  server) `On my local network can't be used with <A name>'s server` (2i Q4, Q5; before 2i, `<A name> already uses
  this server` (C3)).
- **Crosses:** UI (`CustomProviderPage`, the model form) → frb `save_custom_provider` → core (the save rules:
  URL, widened model ids, MCP origins, local network on a built-in's origin).

### J41. No built-in key at all

- **Not walked on the emulator since the journey audit of 2026-12-07:** desktop and widget tests (Coverage).
- **Preconditions (when it ran):** the spec's J41 starts from a fresh install; the `ui` suite has no data reset
  short of a reinstall, so the journey removes every built-in key instead (**A**'s; J39 removed **B**'s), which
  leaves the same state for providers: no built-in usable, only `lan`.
- **Steps:** Settings → Providers → add `lan` as in J38 (Fetch models, Add 2); then every built-in with a key →
  **Remove key** → **Remove**, and any other custom provider deleted. The drawer's **New conversation**; in the
  required picker pick `lan-a` (`Also make this the default` on); Continue; send `hello, only lan`; Settings.
- **Expected:** no built-in has a key and `models()` lists `lan`'s models only; the Providers screen shows `lan`
  under Custom and the built-in rows under their own names; the picker shows the `lan` group and no built-in name;
  the answer holds `auth none` (the runtime still runs on `lan` alone); Chat's model segment names `lan` and Chat
  shows no built-in name; Settings' Default model reads `lan` and Settings shows no built-in name (C21: no
  provider is special).
- **Crosses:** UI (Providers, the required picker, Chat, Settings) → frb → core (the boot gate on any usable
  provider, the registry) → JS (`openai-completions`) → mock.

### J46. Two built-in providers on one address

- **Preconditions:** the J38 data dir; neither shared row has a key (`sharedOriginRows`: the first two built-in
  rows in table order with the same origin host, skipping rows with no chat model; today `opencode` and
  `opencode-go`). Else it fails at once (`J46 needs both rows keyless`). It reads no other journey's state.
- **Steps:** for each of the two rows: Settings → Providers → the row → `API key` `test-key` → Save key; back.
  Then for each row: a new conversation; search the row's name in the model segment's picker; pick its first listed
  model and first level; close the sheet; send `hello shared 1` (first row) or `hello shared 2` (second). Then
  each row → **Remove key** → **Remove**.
- **Expected:** `Key saved.` twice; both pages show `Sent only to <the same host>.`; each answer holds
  `auth ok` and its model segment names that row; `Key removed.` twice; afterwards neither row has a key and the
  default model is what it was before J46 (picks are per conversation).
- **Crosses:** UI (`BuiltinProviderPage`, the model sheet, the status row) → frb `set_provider_key`,
  `remove_provider_credential` → core egress (the key names the provider) → JS → mock.

### J47. Anytype through the in-APK fake bridge

- **Preconditions:** J46's data dir; no Anytype server yet. The debug APK carries a fake Anytype bridge in its debug
  source set (`app.pidroid.debug.anytype`): `FakeBridgeService` on the bridge's `io.anytype.apibridge.BIND` action
  (the library's AIDL, version 3), `FakeApprovalActivity` on `io.anytype.apibridge.APPROVE` (one `Allow`, armed
  after 600 ms) and, in Rust, a loopback MCP server for Anytype's small tier (`/mcp/small`, read-only `find` and
  `read`, an MCP session, a bearer key made once per process; `core/pidroid-core/src/anytype/fake.rs`, debug op
  `anytypeFake` `start`, `rotate`, `approve`, `reset`, `status`). The debug core pins the APK's own signing
  certificate (`DebugHooks.anytypeTestPin`), so `findInstalled` finds PiDroid itself; the release pin never does.
- **Steps:** Settings → MCP servers → **Add Anytype** (one trusted package: saved at once as `anytype`). Open its
  tile; **Allow PiDroid in Anytype**, then `DRIVE` `sleep 1 ; tap Allow` on the fake's screen. On the server view
  turn on `Allow read-only tools without asking`; Back twice. A new conversation:
  `pidroid-call:tool_search {"query":"anytype find"}`, `pidroid-call:mcp__anytype__find {"query":"J47"}`,
  `pidroid-call:mcp__anytype__read {"object":"1"}`. Debug op `anytypeFake rotate` (the fake moves to a new port and
  the old one refuses connects); one more `find`; Settings → MCP servers until the tile is connected; back to the
  conversation; `find` again.
- **Expected:** the tile shows `Anytype has not allowed PiDroid yet.` and **Add Anytype** is gone; after the tap the
  server view shows `Connected · 2 tools`, and once read-only tools are allowed both `find` and `read` read `Runs
  without asking (the server marks it read-only)`; `find` answers `Tool result:` holding `1. J47 page` and `read`
  `1 body`, neither with a card. The call after the move may fail (the Agent-not-connected Copy or a connect
  error; it is logged as `INFO`); the tile is `Connected · 2 tools` again and the last `find` answers `1. J47 page`
  with no card (the pins and the opt-in survived the port change).
- **Crosses:** UI (`AddAnytypeSheet`, `AnytypeView`, the armed Allow) → Pigeon `anytypeApprove` → Android
  (`MainActivity`'s result launcher, `AnytypeHost`, `LibraryAnytypePort`, the library's bind and pin check, the
  death watch) → the fake bridge → frb `anytype_approval_done` → core (the link, the key in memory only, egress to
  exactly the live endpoint, reconnect on a refused hop) → JS (pi-mcp) → the fake's MCP server. It also shows that
  cleartext loopback from Rust needs no network security config.

### J42. Sign in with OpenRouter

- **Preconditions:** J47's data dir: **A** (J1) and **B** (J37) keyed, `lan` set up (J38), the two shared rows
  keyless again (J46), the default an **A** model (J22), the `anytype` server connected (J47); OpenRouter has no
  credential.
- **Steps:** Settings → Providers → OpenRouter → `Sign in with OpenRouter`. Then `DRIVE` taps `Allow` in the
  browser, preceded by optional taps on Chrome's first-run buttons when present (`Use without an account`,
  `No thanks`, `Accept & continue`). The page shows `PiDroid is signed in to OpenRouter. You can close this tab.`,
  and `DRIVE` taps `Return to PiDroid`. The two links are reached by keyboard (`press`: Tab, then Enter): Chrome
  reports a web node's bounds in CSS pixels from the web view's corner, so a tap at them misses. Then a new conversation, pick an OpenRouter model, and send `hello openrouter`.
  The journey ends signed in; J45 signs out.
- **Expected:** `Signed in to OpenRouter.`; the status is `Signed in`; the answer holds `auth ok`.
- **Crosses:** UI → frb → core (session, listener, exchange) → Android (`SignInService`, Custom Tab,
  `SignInReturnActivity`) → Chrome → mock.

### J43. Sign in with ChatGPT

- **Preconditions:** J42's data dir (OpenRouter signed in; OpenAI has no credential).
- **Steps:** Settings → Providers → OpenAI → `Sign in with ChatGPT`; `DRIVE` presses `Allow`, then `Return to
  PiDroid` (as J42). Then a new conversation, an OpenAI model, send `hello chatgpt`.
- **Expected:** `Signed in to OpenAI.`; the status is `Signed in`; the answer holds `auth ok`. Cancelling from the
  waiting sheet (`Sign-in cancelled.`, port 1455 freed) is desktop `signin_app.rs` `cancel_ends_and_frees_port`
  and `sign_in_sheet_test.dart` since the journey audit of 2026-12-07.
- **Crosses:** UI → frb → core (session, fixed-port listener, token exchange, refresh) → Android (`SignInService`,
  Custom Tab, `SignInReturnActivity`) → Chrome → mock.

### J44. A sign-in that expires again

- **Not walked on the emulator since the journey audit of 2026-12-07:** desktop and widget tests (Coverage).
- **Preconditions (when it ran):** J43's data dir and conversation.
- **Steps:** debug op `mockArmOAuth` `expires_in` 60, then sign in with ChatGPT as in J43 (the same method: no replace
  dialog). `mockArmOAuth` `invalid_grant`. Open J43's conversation and send `hello expired`, then send again and
  `Cancel` the required picker. Providers → OpenAI. Reset `expires_in` to 3600, sign in again; send in the same conversation.
- **Expected:** the first turn fails with Rust's `sign_in_expired` text (`OpenAI needs you to sign in again in
  Settings → Providers.`), which proves the refresh was refused and the stored sign-in dropped; the second Send opens
  the required picker with `This conversation's provider needs you to sign in again.`; OpenAI's status is `Sign in
  again`; after the new sign-in it is `Signed in` and a new send answers `auth ok`.
- **Crosses:** UI → frb → core (refresh, the expired shape, egress refusal, the required picker) → mock (debug op).

### J45. Sign out of both

- **Preconditions:** J43's data dir (OpenRouter and OpenAI signed in).
- **Steps:** Settings → Providers → OpenRouter → `Sign out`; the dialog shows `Sign out of OpenRouter?` and the line
  that the key stays on the OpenRouter account; `Sign out`. OpenAI → `Sign out` (no key line) → `Sign out`. Then open
  J42's and J43's conversations and send in each (`Cancel` closes each required picker).
- **Expected:** `Signed out of OpenRouter.` and `Signed out of OpenAI.`; both statuses `No key`; each conversation opens
  the required picker with `This conversation's provider has no key. Add one in Settings → Providers, or choose
  another model.` (Since the journey audit of 2026-12-07 the one end-to-end proof of this picker; **A** and **B** keep their
  keys.)
- **Crosses:** UI → frb → core (sign-out, the registry) → the required picker.

### J48. Sign in to an MCP server, and renew the token

- **Preconditions:** J45's data dir (Chrome's first-run screens are handled by J42); no MCP server named `signin`.
  The journey reads no other journey's state. The mock serves an MCP authorization server for `https://mcp.test/mcp-oauth`
  (its sign-in service is `as.test`; debug ops `mockArmMcpOAuth` and `mockMcpOAuthCounts`).
- **Steps:** read `mockMcpOAuthCounts`, then `mockArmMcpOAuth {arm:"expires_in", expiresIn:31}` (every token the mock
  issues now expires in 31 s, inside the 30 s renewal margin a second after it is issued). Settings → MCP servers →
  **Add server**: `Name` `signin`, `Server URL` `https://mcp.test/mcp-oauth`, `Authentication` `Sign in`
  (`On my local network` stays off); **Save**; wait for the tile's `Sign in needed`. Open `signin`'s server view →
  `Sign in` → the confirm sheet → `Continue` (once its `onPressed` is set, after the sheet's entrance and arming, as J47 waits; not `waitArmed`, so no
  `CARD` line is logged for the sheet) → `DRIVE` `press Allow ; expect PiDroid is signed in to signin. You can close this tab. ; press Return to PiDroid`
  (the links by keyboard, as J42). On the server view turn on `Allow read-only tools without asking` (Phase 4 F5:
  otherwise `echo` files a card); Back twice. A new conversation: `pidroid-call:tool_search {"query":"signin echo"}`,
  then `pidroid-call:mcp__signin__echo {"text":"J48-ECHO"}`. `mockArmMcpOAuth {arm:"expires_in", expiresIn:3600}`.
  Settings → MCP servers → `signin` → `Sign out` → the dialog's `Sign out`, then **Delete** (confirm).
- **Expected:** the confirm sheet shows `Sign in to signin at as.test?`; `Signed in to signin.`; the server view and the
  row show `Signed in at as.test` and `Connected · 2 tools`; `echo` reads `Runs without asking (the server marks it
  read-only)` once the opt-in is on; `Tool result:`, the untrusted-content frame, then `J48-ECHO` with no card, no sign-in sheet and no `MCP server needs you
  to sign in` notice; `mockMcpOAuthCounts.refreshes` grew by at least 1 since the first step (Rust renewed the token
  inside egress); `Signed out of signin.`; after Delete the row is gone.
- **Crosses:** UI (`McpServerView`, the confirm and waiting sheets) → frb `start_mcp_sign_in` → core (discovery,
  `AuthHttp::discovered`, the session, listener, `iss`, exchange) → Android (`SignInService`, Custom Tab,
  `SignInReturnActivity`) → Chrome → mock; then JS (pi-mcp with the `AuthProvider`) → egress (token substituted, refresh)
  → mock `/mcp-oauth`.

### J49. An MCP server that needs a sign-in, from the Inbox

- **Preconditions:** J48's data dir; no MCP server named `later`.
- **Steps:** Settings → MCP servers → **Add server**: `later` at `https://mcp.test/mcp-oauth`, `Authentication` `None`;
  **Save**; wait for the tile's `Sign in needed`. Open the Inbox. On the `MCP server needs you to sign in` card tap
  `Sign in` → `Continue` (armed as in J48) → `DRIVE` `press Allow`, then `press Return to PiDroid`. Open `later`'s
  server view and turn on `Allow read-only tools without asking`; Back twice. A new conversation:
  `pidroid-call:tool_search {"query":"later echo"}`, then `pidroid-call:mcp__later__echo {"text":"J49-ECHO"}`.
  Settings → MCP servers → `later` → **Delete** (confirm); open the Inbox.
- **Expected:** the card's body is `later needs you to sign in.`; the tile showed `Sign in needed` before the sign-in;
  after it, `Signed in to later.`, the card is gone, and `Tool result:`, the untrusted-content frame, then `J49-ECHO` with no card; after Delete, the Inbox
  reads `Nothing needs you.`.
- **Crosses:** UI (`NoticeCard`, `startMcpSignIn`) → frb `start_mcp_sign_in` → core (the notice, discovery,
  `AuthHttp::discovered`, the session, listener, `iss`, exchange) → Android (`SignInService`, Custom Tab,
  `SignInReturnActivity`) → Chrome → mock; then JS (pi-mcp with the `AuthProvider`) → egress (token substituted) → mock
  `/mcp-oauth`.

### J50. Allow for this conversation

- **Preconditions:** J49's data dir; no grant for `/files/j50.md`.
- **Steps:** A new conversation: `pidroid-call:write {"path":"/files/j50.md","content":"one"}`; on its card choose `This conversation`
  (armed), `Allow`. The same write with `"two"`. A second new conversation: the write with `"three"`; `Deny` (Once).
  Settings → Permissions; Back. Open the first conversation again from the drawer: the write with `"four"`; `Deny`.
  (Between those, in Permissions: tap `Revoke all` on the first conversation's block.)
- **Expected:** the first write answers `Tool result: Successfully wrote to /files/j50.md`; the second answers the same with no card; the
  second conversation asks (a card), and `Deny` fails the call; Settings → Permissions holds a block headed `In “…”` (or `In a conversation`), keyed by the first conversation, with a row for `j50.md` whose status says `This conversation`; after `Revoke all` the block is gone;
  in the first conversation the write asks again (a card) and `Deny` fails the call.
- **Crosses:** UI (`ApprovalCard` scope chips, `GrantsPage` thread blocks) → frb `answer_approval`, `grants`, `revoke_thread_grants` →
  core (conversation-scoped grants, the thread key) → JS runtime (the write tool's approval).

### J51. Turn on the calendar in Settings

- **Preconditions:** J50's data dir; Android's `READ_CALENDAR` not granted (the `ui` run grants only notifications).
- **Steps:** Settings → Device access. On the `Calendar` row tap `Turn on`; in the dialog `Continue`; `DRIVE` `pick Allow`
  (Android's permission dialog). Back, then `Device access` again.
- **Expected:** the row reads `Android permission: Off` before; the dialog shows the declaration's disclosure word for word
  (`PiDroid can let the agent read the calendars you choose. What it reads is sent to your model provider. The agent
  cannot change your calendar. Android will ask you next.`), and Android's dialog comes only after `Continue`; afterwards
  the row reads `Android permission: On`, also after Back and re-entry.
- **Crosses:** UI (`DeviceAccessPage`) → frb `device_access` → core (the `/device/calendar` declaration's
  `androidPermission`) → Pigeon `permissionGranted`, `requestPermission` → Android (`HostChannel`, the runtime
  permission dialog).

### J52. A day of the calendar, through the picker

- **Preconditions:** J51 (`READ_CALENDAR` on); no grant on `/device/calendar`.
- **Steps:** `DRIVE` `grant calendar` (run.cloud grants the Calendar permissions, `WRITE_CALENDAR` included, which the
  debug seeder needs; P20); the test channel's `seedCalendar` (retried until the grant has landed) writes the test
  calendars (`CalendarSeeder`). A new conversation: `pidroid-call:calendar_events {"from":"2027-01-07","to":"2027-01-07"}`;
  on its card untick `PiDroid Test Personal · pidroid-test`, choose `Always`, wait until `Allow` is enabled, `Allow`.
  Then `pidroid-call:calendar_list {}`.
- **Expected:** the card reads `calendar_events wants to read your calendar` with the picker headed `Calendars it may
  read`, its rows `PiDroid Test Work · pidroid-test` and `PiDroid Test Personal · pidroid-test` ticked (the hidden
  calendar is not preselected); the result (read whole from the conversation, since the mock's answer keeps 600
  characters) starts with the untrusted-content frame and holds `Standup` and `Secret thing` but not `Dentist`
  (Personal's). `calendar_list` asks nothing; its result names `PiDroid Test Work` and `"notAllowed":2` (Personal and
  Hidden).
- **Crosses:** UI (`ApprovalCard`, `ChoicePicker`) → frb `answer_picked_approval` → core broker (the picker from the
  `list` op, item grants) → JS (`calendar` built-in, `pidroid:device`) → core device (`/device/calendar` schemas) →
  Android (`CalendarSource`, the Calendar provider's `Instances`).

### J53. Search the calendar and read one event

- **Preconditions:** J52's Always grant on `PiDroid Test Work` and the seeded calendars.
- **Steps:** A new conversation: `pidroid-call:calendar_search {"query":"Standup","from":"2027-01-01","to":"2027-01-31"}`.
  From its result (the JSON after the frame) take the 2027-01-14 occurrence's `calendarIds` key, `baseEventId` and
  `utcStart`; `pidroid-call:calendar_event` with them as `calendarId`, `eventId` and `begin`. Settings → Permissions.
- **Expected:** neither call asks; the search finds three `Standup` occurrences (01-07, 01-14, 01-21 moved; 01-28 is
  excluded); the event's result starts with the frame and holds `Room 4, bring notes` and `alex@example.com`;
  Permissions has a row `Read your calendar: PiDroid Test Work` whose status starts `Allow · Always`.
- **Crosses:** JS (`calendar` built-in) → core broker (the item grant covers the occurrence's calendar) → core device →
  Android (`CalendarSource`: `Instances` search, the event with its attendees); UI (`GrantsPage`).

### J54. A chart follows a slider, with no model request

- **Preconditions:** key set; a new conversation.
- **Steps:** a turn whose model calls `render_ui` with the `a2ui` skill's worked example: a `Slider`
  (Amplitude, bound to `$/a`, starting at 2), a readout `Text(evaluate("a", {a: $/a}))` and a line `Chart`
  over `sample("a*sin(b*x)", {a: $/a, b: $/b}, 0, 6.28, 200)`. Drag the Amplitude slider to the right.
- **Expected:** before the drag the readout is `2` and the chart's spoken summary says `y from -2 to 2`; after
  it the readout and the summary hold the slider's new value (the curve was redrawn), and the conversation has
  no new item: no action message, no model turn.
- **Crosses:** JS (`render_ui`, the charts catalog, `compileUi`) → core surface store → UI (`SurfaceView` with the
  basic and charts catalogs, `@call` re-evaluating `sample` and `evaluate` on the data change, `fl_chart`).

### J55. The assistant changes a line of PiDroid's own code, and the user rolls it back

- **Preconditions:** key set; the original code runs (no change installed); a new conversation.
- **Steps:** an `edit` of `runtime-js/src/builtins/git/index.ts` in the working copy at `/files/repos/pidroid` that
  changes the start of the `git` tool's description to `Run a git operation (edited on this phone) with isomorphic-git`,
  the `git` tool's `add` and `commit`, `propose_source_change`. Inbox: the card `Change PiDroid itself?` with the diff
  and `Build: passed`; **Install**. Then `tool_search` for `isomorphic-git`. Settings → PiDroid's own code →
  **Original code**, then `tool_search` again.
- **Expected:** `propose_source_change` answers `Proposed commit` once the build and the smoke tests passed
  (the line `INFO edit_builtin: the candidate was built and smoke tested in about <n> ms` is the first build's time); the
  card shows the new wording in its diff; after Install the card goes, one version is the running code and the agent
  restarts when it is idle; a following `tool_search` result shows `Run a git operation (edited on this phone)`;
  after Original code no version runs and the result shows `Run a git operation with` again.
- **Crosses:** JS (`source-edit` built-in, `fs-tools`) → core (`source_propose`, the candidate build in
  the converter and the smoke suite in the runtime child, the install at idle, the bytecode cache) → UI (`SourceCard`,
  `SourcePage`).

### J56. An edit that does not build never gets a card

- **Preconditions:** key set; a new conversation.
- **Steps:** as J55, but the `edit` of `src/core/source-edit/index.ts` leaves a string unterminated (`"/files/repos/pidroid;`), then `propose_source_change`.
  Inbox.
- **Expected:** the tool call fails, and its result starts `The change was not proposed to the user, because the
  candidate did not pass` and names `src/core/source-edit/index.ts` (the build's located error); the Inbox has no
  source card; no version is installed or running.
- **Crosses:** JS (`propose_source_change`) → core (`source_propose` waits for the candidate; a failed build abandons the
  proposal) → UI (the failed tool row, the Inbox).

### J57. A change that loops at load falls back to the original code

- **Preconditions:** key set; the original code runs.
- **Steps:** the debug op `sourceLoopInstall` (the one hook of this journey: it installs a fixed change, `src/host.ts`
  with `for (;;) {}` appended, as the running version with no proposal, no build and no smoke tests, which a looping
  change would never pass) then the debug op `sourceRestartAgent` three times (each closes the agent and starts it
  again, as a process start does). Inbox. A turn.
- **Expected:** the first two starts fail (status `failed`) with the version still the running one; the third starts
  the original code (status `running`) and the version is set aside (`kept PiDroid from starting`); the Inbox shows
  `PiDroid went back to its original code`; a turn answers.
- **Crosses:** core (boot watchdog counting `Agent::start`, `fall_back_to_base`, the Inbox notice) → UI (Inbox).
- **Hook:** `sourceLoopInstall` and `sourceRestartAgent` are ops of the debug core (`jni/debug.rs`, `test-hooks` only), and
  `scripts/release-check.sh` fails a release core that holds either name or the code's marker
  `pidroid-journey-loop-at-load` (the debug core is the positive control).

### J58. A reminder fires in the background

- **Steps:** a turn whose model calls `schedule_create` for a message-only reminder a minute ahead; the card shows
  the time (`in 1m`); **Allow**; Home; wait past the due time; tap the notification in the shade.
- **Expected:** the notification (the label) posts at the due time with the app in the background; tapping it opens
  the conversation, whose feed shows `Scheduled: <label>`.
- **Crosses:** JS (`schedule` built-in task sleeping to the due time) → core waker (the must-fire alarm) → Android
  `Waker` → `notify` (`device:notify.post`) → `MainActivity` route → UI.

### J59. A remind-then-act schedule delivers its prompt when the notification is tapped

- **Steps:** a `schedule_create` for a time the clocks skip (refused, no card); then a reminder with a `prompt` and
  `start: on_open` a minute ahead; **Allow**; Home; wait; tap the notification.
- **Expected:** the skipped time is refused before any card, naming the zone and a time to use; the notification posts
  at the due time; the tap opens the conversation, shows `Scheduled: <label>` and delivers the prompt as a turn, which
  the mock answers.
- **Crosses:** as J58, plus the notification's tap signal → the task's `deliver` phase → an admitted input.

### J60. A reminder survives the app being killed before it is due

- **Steps:** a turn whose model calls `schedule_create` for a message-only reminder a minute ahead; **Allow**; Home;
  the process is killed before the due time.
- **Expected:** with the turn over, only the schedule's alarm is armed, about a minute ahead. The alarm restarts the
  process (start reason `ALARM`) at the due time, the core fires the reminder with no UI (its notification is posted
  within 40 s of the due time), and `schedule_list` shows the schedule `done`.
- **Crosses:** core waker → Android `Waker` (alarm) → `PlatformReceiver` → core boot and Durable recovery → JS
  schedule task → `notify`.

### J61. A reminder still fires while the awake cap has paused the app's background work

- **Steps:** a reminder a minute ahead; **Allow**; the debug op `awakePause` (as if the awake cap's hour had run out);
  Home; wait past the due time; tap the notification.
- **Expected:** under the pause the core still reports the schedule's alarm (a minute ahead, no service); the alarm
  clears the pause and the reminder posts and opens its conversation as in J58.
- **Crosses:** core awake cap (`capped(alarm_at_ms)`, `App::alarm`) → Android `Waker` → JS schedule task.
- **Hook:** `awakePause` is an op of the debug core (`jni/debug.rs`, `test-hooks` only).

### J62. A cancelled reminder never fires

- **Steps:** a reminder a minute ahead; **Allow**; `schedule_cancel` with its id; `schedule_list` with
  `include_finished`; Home; wait past the due time; open the app.
- **Expected:** `schedule_cancel` answers `Cancelled <id>.`; the list shows the schedule `cancelled`; after the due
  time the conversation has no `Scheduled: <label>` entry.
- **Crosses:** JS (`schedule_cancel` waking the task's cancel key) → core waker. Not covered here: cancelling a
  schedule whose reporting run is in progress (no report is made), which needs a run that is still going when the
  cancel arrives; `runtime-js/test/schedule.test.mjs` covers it.

### J63. The status row's model segment

- **Preconditions:** key set; the default model stored (`ensureKey`).
- **Steps:** a new conversation; send `hello`; tap the status row's model segment.
- **Expected:** the segment is the `status-line` built-in's surface (slot `status`, key `model`): after the answer it
  shows the default's provider name and `<model> · thinking <level>`; the tap opens the `Choose model` sheet with
  the conversation's model picked. (Picking through it is J22.)
- **Crosses:** JS (`status-line` built-in, `setSlot`) → core slot store → UI (`UiSlotRow`, `SurfaceView` with the
  app's `/app` data, the `pidroid-app` catalog's `openModelPicker`) → the model sheet.

### J64. An extension's command asks the user, across a force stop

- **Preconditions:** key set; a new conversation.
- **Steps:** the agent copies the shipped `plan-notes` example (`/resources/examples/extensions/plan-notes/`) into its
  drafts with a `codemode` script and proposes it; Inbox → **Install**. Back in the conversation, type `Release` and
  choose `/plan` under Commands in the `/` sheet. Answer the first dialog `Write tests`. While the second dialog is
  open the driver force-stops the app and opens it again (`terminate`, `launch`). Open the drawer; open the
  conversation. Answer `Ship it`, then an empty step.
- **Expected:** the chat shows the run's row `Ran /plan · plan-notes`; the dialog (`plan-notes asks`, title
  `Release`, the field's hint `First step`) shows in place of the composer. After the restart the conversation's
  drawer row carries `Waiting for you`, and the second dialog (`Next step (empty to finish)`) shows again: the run
  reran from the top with the first answer replayed. Once the plan ends the composer is back, the widget above it
  shows `Release`, `○ Write tests` and `○ Ship it`, the status row shows `Plan 0/2` beside the model segment, and
  the conversation holds `My plan "Release": 1. Write tests; 2. Ship it` as a user message with no answer after it.
- **Crosses:** JS (`propose_extension`, `pidroid:ui` `registerCommand`, `ctx.ui.input`, the `pidroid.ext-run` task,
  `setSlot`, `sendUserMessage` with `triggerTurn: false`) → core (the command list, run dialogs in `policy.db`, the
  waiting flag, the slot store) → Android (`UserStop`: the force stop, the open that resumes) → UI (the `/` sheet's
  Commands, `RunRow`, `UiCustomInputView`, the drawer badge, `UiSlotStack`, `UiSlotRow`).

### J65. A tap on an extension's widget, with no model turn

- **Preconditions:** J64's conversation with its plan.
- **Steps:** tap `○ Ship it` in the widget above the composer.
- **Expected:** the step reads `✓ Ship it` and the status row `Plan 1/2`; `○ Write tests` is unchanged. The mock
  serves no request and no answer comes (the tap starts no turn), and the chat shows no run row for the tap.
- **Crosses:** UI (`UiSlotSurfaceView`: the tap under the surface key `slot:aboveComposer:plan-notes:plan`) → core
  (routing to the owning extension) → JS (the `pidroid.ext-run` task, `onAction`, `updateSlot`) → core slot store →
  UI.

### J67. The assistant shares a change to PiDroid's own code

- **Preconditions:** a mock GitHub (`scripts/emulator/mock-github.mjs`) whose `garyp/pidroid` is a copy of the
  checkout the APK was built from, on the emulator's loopback through `scripts/emulator/tunnel.mjs`
  (`scripts/emulator-selftest.sh` sets both up; needs `*.run.cloud`); a dummy GitHub token; a new conversation.
- **Steps:** with the `git` tool in `/files/repos/pidroid`: `fetch` (so the push sends only the new objects, as from a
  clone), branch `journey-share` from the `pidroid-base-*` tag, edit
  and commit; `push`; the `github` tool's `openPullRequest`, `updatePullRequest` and `findPullRequest`; `commit` with `amend`, then `push` with
  `force: true`. Each card is allowed once.
- **Expected:** the mock has the branch and pull request 1; a card of the edit says
  `Update pull request #1 of garyp/pidroid`; a card of the force push says it may not be reversible and
  `Force push to branch journey-share`; the branch moved, the title changed and `main` did not.
- **Crosses:** JS (the `git` and `github` tools, the gate) → core (egress, the sealed token, approvals) → UI (the cards) → GitHub.
- **Not covered:** real GitHub, and fetching the real repository on the device.
- **When:** with the full run at a release, or alone for a change to the `git` or `github` tool, GitHub access or PiDroid's own
  source folder.

### J68. A set-aside version is tried again

- **Preconditions:** after J55, which leaves a working version of PiDroid's own code with the original code running.
- **Steps:** the debug op `sourceSetAside` sets the version aside; in Settings → PiDroid's own code, tap it and **Try
  again**. Back on the original code, install the looping change (`sourceLoopInstall`), set it aside and try it again.
  Mark the first version replaced by an update and tap it.
- **Expected:** the dialog says why it was set aside; the working version then runs. The looping one does not start: the
  page says so, it stays set aside and the original code runs. The replaced row says "Carried forward into version N"
  and offers nothing.
- **Crosses:** UI (Settings) → core (`jsbuild/retry.rs`) → runtime restart.
- **When:** with the full run at a release, or alone for a change to PiDroid's own code versions.

### J69. A question from the notification

- **Preconditions:** key set; notifications allowed; two conversations.
- **Steps:** in a new conversation the assistant asks with `ask_user` (`Which colour should the shed be?`, options `red`
  and `green`); open the other conversation; Home; the notification shade; tap the notification `Assistant has a
  question`; tap `green`.
- **Expected:** the notification names who asks and not the question; the app opens on the question's conversation with
  the question in place of the composer; the model gets `The user answered: green`; the question leaves the composer's
  place and the Inbox, and the chat shows it with the answer `green`.
- **Crosses:** JS (`ask_user`, `pidroid:ui` `ask`) → core (the waiting dialog, `HostBridge.showAsks`) → Android
  `AskNotifier` → UI (the route, `UiCustomInputView`) → core (the answer) → JS resume.

### J70. A proposed extension from the notification

- **Preconditions:** key set; notifications allowed; nothing waits in the Inbox.
- **Steps:** in a new conversation the assistant copies the shipped `plan-notes` example and proposes it
  (`propose_extension`); Home; the notification shade; tap the notification `PiDroid asks for your review`; **Dismiss**
  on the card.
- **Expected:** the notification reads `Extension plan-notes`, with no version, description or Install action; the app
  opens on the Inbox with the card `Install plan-notes 1.0.0?`; after **Dismiss** the Inbox reads `Nothing needs you.`
- **Not on the device:** a failed install alerts again and nothing alerts while installing (`ext_propose.rs`,
  `ui/inbox.rs`, Robolectric `notify/AskNotifierTest`); the sound without a pop-up is the channel's importance, which
  the last checks.
- **Crosses:** JS (`propose_extension`) → core (the review, `HostBridge.showAsks`) → Android `AskNotifier` → UI (the
  route, `ReviewCard`) → core (the answer).

### The cold-start timing line

Not a journey with an expectation: `cold_start_timing` logs `INFO cold_start: first start <a> ms (js_pipeline <b> ms, load <c2> ms),
cached boot <c> ms (js_pipeline <d> ms, load <e> ms), phases first [...], cached [...]` (`bootTimes`, the measure of suite `perf`: a first
start in a fresh data directory, which unpacks the base and seeds its prefilled bytecode cache, then loads it; against
starts with the build already cached). Task 21 of Phase 7 reads it against the Phase 7 gates.

## Coverage

Before: what the emulator tests covered when Phase 1 was built (`ui` suite of plan 1c/1d and the
native suites). After: the test that walks the journey now. `ui:` is a test in
`ui/integration_test/app_test.dart`; `all/<suite>:` a native self-test in `SelfTest.kt`.

A `ui` run carries on past a failed journey or drive (`KEEP_GOING=0` stops at the first) and ends by printing the
command that reruns the journeys that did not pass, with the same APK. A crash, PiDroid's own error dialog, or 60 s
(`QUIET_S`; about twice the longest gap measured in passing runs, 28 s in `ui`) with no test line ends it within
seconds and deletes the emulator. The self-test suites stop at their first failure (`KEEP_GOING=1` runs on).
The debug APK's heartbeat is 10 s (tick 4 s; release 60 s, journey audit Part 3), so `kill_resume_via_alarm` waits
~10 s for the alarm, not ~60 s.

Last `all` run after the on-device slimming (2026-12-11, run.cloud API 36, 12 self-tests moved to Robolectric and plain JVM tests; `ui/android/TESTING.md`): `all` 45 of 45 (failed=0, expected=45) in 5m52s with the build (was 57 of 57 in 4m52s with the build at 394aefd; the build now also compiles the other agents' uncommitted work, so the totals are not like for like). A first run failed on a runtime bundle hash mismatch because `runtime-js/dist` was rebuilt by another agent mid-build; the rerun passed. `runcloud android list --json` prints `[]`.
Sharded `ui` run (2026-12-11, run.cloud API 36, `UI_SHARDS=3`, the host busy with other builds, load average about 11): 44 of 44 (failed=0, expected=44) in 758 s (12m38s) with the three builds, against 18m47s on one emulator; shards of 23, 13 and 10 tests. The first sharded run found one more hidden dependency: `mcp_needs_sign_in_from_inbox` pressed `Allow` in Chrome's first-run screens, which an earlier browser journey had dismissed (now `chromeFirstRun()`, once per process). Each of `anytype_fake`, `budget_limit_and_count`, `export_restore` and `mcp_needs_sign_in_from_inbox` then passed alone with `UI_ONLY` (1 of 1). The `--cards` table builds from the combined `ui.log`. `runcloud android list --json` prints `[]`.

Before the slimming (history: `all` was 57 of 57 then, 45 now) (2026-12-11, run.cloud API 36, the Phase 6b phase end, Task 13, at 613b923 plus the `emulator-selftest.sh` permission reset, committed afterwards in 3cbbe1e): `ui` 44 of 44 (failed=0, expected=44) in 18m47s with the build (from 14:04 UTC), all 24 drives OK, longest gap between test lines 35 s; J51 (`calendar_turn_on_in_settings`, 13.9 s) passed: the disclosure text word for word, Android's dialog only after `Continue` (answered by `drive` `pick Allow`), the row `Android permission: On` after the app returned and after Back and re-entry; J52 (`calendar_day_with_picker`, 8.5 s) and J53 (`calendar_search_and_event`, 4.8 s) passed, J53 calling `calendar_event` with the 2027-01-14 occurrence's `utcStart` as `begin` (the test checks the date prefix; the `Z` suffix was not seen in a log line); W16's cards 23 shown, 23 answered (`docs/perf/2026-12-11-cards.md`); J17 logged `Requests: 125 of 500`. The first `ui` run failed fast at J51 after journeys 1-40 and J52 had passed: the emulator comes up with the Calendar permissions already granted, so the row read `On` where the test expects `Off`; the script now resets them (`runcloud android permissions reset … calendar`) before a `ui` launch. Subset runs (`UI_ONLY`) then passed `set_key_boots`, J51, J52 and J53, and `budget_limit_and_count` (38 of 500); they failed `budget_limit_and_count` (9, 15 of 500, the test needs 20 requests from earlier journeys), `export_restore` (needs `instructions_saved_and_reach_model`, `conversations_manage` and `provider_custom_keyless` first; one picker miss on the `PiDroid test docs` root after a `Bluetooth keeps stopping` dialog) and `conversations_manage` only because a subset leaves out what they depend on. Per the owner, one full `ui` run followed and passed 44 of 44, covering all of them. `all` 57 of 57 (failed=0, expected=57) in about 8m with the build (run beside the first `ui` run, so the build waited on its lock), both drives OK, longest gap 10 s. `perf` 6 of 6: `bootMs` medians of 5, source 1,088.3 ms, bytecode 892.3 ms, preinstalled 521.0 ms (`runtime_spawn` 115-119 ms of each; 6a: 1,053.5, 868.0, 506.2). `scripts/test.sh` passed in 34m07s with the Flutter and Android steps (the Robolectric step ran) and `PIDROID_REQUIRE_AUDIT=1`: runtime-js 368, no-hooks lib 229, workspace 2147 passed (6 skipped), remote-runtime pass 153 passed (2 skipped), Flutter 537 passed. A first `test.sh` run was stopped because it lacked Flutter and `ANDROID_HOME` on PATH and would have skipped those steps; it was rerun with the environment set. `runcloud android list --json` prints `[]`.
Before (2026-12-11, run.cloud API 36, the Phase 6b mid-phase run, Task 9, at 394aefd): `ui` 41 of 41 (failed=0, expected=41) in 18m27s with the build (from 11:09:56 UTC), all 22 drives OK, longest gap between test lines 35 s; the journeys on the typed device results passed on the JSON text (`share_text` on `"shown":"activity"`, `notify_opens_conversation` on `{"shown":"notification"}`, `surface_link` opening `tel:` through `open_url`); W16's cards 22 shown, 22 answered; J17 logged `Requests: 117 of 500`. `all` 57 of 57 (failed=0, expected=57) in 4m52s with the build, both drives OK, longest gap 12 s, `handlers_match_declarations` and the `calendar` suite's 8 (`provider_lists_calendars`, `weekly_occurrences_carry_rule`, `exception_occurrence_resolves`, `all_day_dates_in_zones`, `outside_ids_never_returned`, `search_finds_title`, `event_detail_full`, `handler_output_validates`) on their first full-suite run, `kill_resume_via_alarm` kill to answered 18,941 ms. `scripts/test.sh` passed at 394aefd in 33m11s with the Flutter and Android steps (the Robolectric step ran: `CalendarSourceTest`, 2 passed) and `PIDROID_REQUIRE_AUDIT=1`: runtime-js 367, no-hooks lib 229, workspace 2141 passed (6 skipped), remote-runtime pass 148 passed (2 skipped), Flutter 525 passed, the notices current. A first `test.sh` at 8c48a6a failed `adversarial_boundary::capability_without_grant_per_kind`: its capability list had no request for the new `/device/calendar` source (fixed in 394aefd, tests only). No flake was seen; the output was not pristine (the same Flutter `tap()` hit-test warning, Gradle deprecation notice and npm `node-domexception@1.0.0` warning as before).
Before (2026-12-10, run.cloud API 36, the Phase 6a phase end, Task 13, at 9f2fb07 with Task 13's docs-only Step 0 edits): `ui` 41 of 41 (failed=0, expected=41) in 17m13s with the build (from 21:54:43 UTC), all 22 drives OK, longest gap between test lines 37 s; J50 (`allow_for_this_conversation`, 13.2 s) passed on its first device run, three `write` cards answered and its Settings row reading `This conversation`, with J3, J8b, J23, J32, J47, J48 and J49 among the passes; W16's cards 22 shown, 22 answered; J17 logged `Requests: 117 of 500`. `all` 49 of 49 (failed=0) in 4m19s with the build, both drives OK, longest gap 11 s, `handlers_match_declarations` passed, `kill_resume_via_alarm` kill to answered 18,947 ms. `perf` 6 of 6: `bootMs` medians of 5, source 1,053.5 ms, bytecode 868.0 ms, preinstalled 506.2 ms (`runtime_spawn` 116–119 ms of each). `scripts/test.sh` passed in 23m10s with the Flutter and Android steps and `PIDROID_REQUIRE_AUDIT=1`: runtime-js 342, no-hooks lib 227, workspace 2102 passed (6 skipped), remote-runtime pass 148 passed (2 skipped), Flutter 524 passed. No run failed and no flake was seen; the output was not pristine: the Flutter `tap()` hit-test warning from `ui/test/catalog_test.dart:69` (pre-6a, since `afdbd3d`; the test passes), Gradle's "Deprecated Gradle features were used in this build" notice and npm's `node-domexception@1.0.0` deprecation warning.
Before (2026-12-10, run.cloud API 36, the Phase 6a mid-phase run, Task 9, at cd87be0): `ui` 40 of 40 (failed=0, expected=40) in 17m01s with the build (20:25:02–20:42:03 UTC), all 22 drives OK, longest gap between test lines 36 s; every journey that answers cards or revokes grants passed on the path model (J3, J8b, J23, J32, J48, J49 among them), J32, J48 and J49 now expecting the untrusted-content frame before each MCP result (8abc827); W16's cards 19 shown, 19 answered; J17 logged `Requests: 109 of 500`. `all` 49 of 49 (failed=0) in 4m16s with the build, both drives OK, longest gap 10 s, the `device` suite's 6 with `handlers_match_declarations` (Kotlin `DeviceSources.call` through JNI on its first device run), `kill_resume_via_alarm` kill to answered 18,926 ms. `scripts/test.sh` passed at cd87be0 in 27m42s with the Flutter and Android steps and `PIDROID_REQUIRE_AUDIT=1`: runtime-js 342, no-hooks lib 227, workspace 2091 passed (6 skipped), remote-runtime pass 139 passed (2 skipped), Flutter 509 passed. Earlier `test.sh` attempts failed on yanked serde 1.0.229 and p521 0.14.0 (b151829), on unformatted `frb_hidden` modules (8eb5c91), on `pidroid-cli` still naming the removed capability types (cd87be0), and once each under load on `mcp_config::token_binding_origin_and_header` and `anytype lifecycle::revoke_files_approval_notice_once` (both pass alone and under stress; not changed). The third-party notices lacked jsonschema 0.65.0 (0c773a5).
Before (2026-12-09, run.cloud API 36, the Phase 5 phase end, Task 15, at 0aa25e8): `ui` 40 of 40 (failed=0, expected=40) in 17m29s with the build (09:02:26–09:19:55 UTC), all 22 drives OK, longest gap between test lines 36 s; J48 (`mcp_sign_in_and_renew`, 45.7 s) and J49 (`mcp_needs_sign_in_from_inbox`, 47.9 s) passed on their first device run, with J32, J42, J43, J45, J46 and J47; W16's cards 19 shown, 19 answered; J17 logged `Requests: 109 of 500`, the day's model requests after every journey (under the 300 default). An earlier `ui` at c2f0780 also passed 40 of 40. `all` 48 of 48 (failed=0) in 4m33s with the build, both drives OK, longest gap 11 s, `kill_resume_via_alarm` kill to answered 18,836 ms; a first `all` at c2f0780 crashed on Android 16's `BadParcelableException` in `getHistoricalProcessStartReasons` (`UserStop`, fixed in 0aa25e8). `perf` 6 of 6: `bootMs` medians of 5, source 1,078.9 ms, bytecode 879.1 ms, preinstalled 513.8 ms (`runtime_spawn` 114–121 ms of each). `scripts/test.sh` passed at c2f0780 in 27m37s with the Flutter and Android steps and `PIDROID_REQUIRE_AUDIT=1`: runtime-js 320, no-hooks lib 229, workspace 2025 passed (6 skipped), remote-runtime pass 139 passed (2 skipped), Flutter 508 passed. A first `test.sh` at 0d6b260 failed `runtime_remote::wrong_build_refuses_start` under load (fixed in 2d9b01e, test hooks only).
Before (2026-12-09, run.cloud API 36, the Phase 5 mid-phase run, Task 12, at 5c179f4): `ui` 38 of 38 (failed=0, expected=38) in 15m30s with the build (05:42:21–05:57:51 UTC), all 20 drives OK, longest gap between test lines 35 s; J32 (`mcp_server_add_and_call`) passed, its token server saved through the sheet that now fills `auth_kind` (Task 8); W16's cards 19 shown, 19 answered. `scripts/test.sh` passed at 5c179f4 in 32m16s with the Flutter and Android steps and `PIDROID_REQUIRE_AUDIT=1`: runtime-js 320, no-hooks lib 229, workspace 2020 passed (6 skipped), remote-runtime pass 139 passed (2 skipped), Flutter 486 passed. A first `test.sh` at 6df09b2 failed `ui_inbox::mcp_sign_in_notice_once` under load (fixed in 5c179f4, tests only).
Before (2026-12-08, run.cloud API 36, the Phase 4b phase end, Task 6, at 5b4044a. They predate the later commits: f400ac8 and c77fefe (docs and the bundled Known limits text) and the review fix that split `adversarial_spend::async_runaway_ui_keeps_answering` into two tests (tests only); none of them was run on the emulator):
`ui` 38 of 38 (failed=0, expected=38) in 15m56s with the build (22:06:58–22:22:54 UTC), all 20 drives OK, longest gap
between test lines 35 s; J17 (`budget_limit_and_count`) and every journey before it fit the new 300-request default,
and no journey needed a change for the composer's Stop button. W16's card table (19 cards shown, 19 answered, in 13
tests) is `docs/perf/2026-12-08-phase4-cards.md`. `all` 48 of 48 (failed=0) in 4m34s with the build, longest gap 11 s,
`runtime_child_isolated` uid 99020, `kill_resume_via_alarm` kill to answered 18,934 ms; the core's start line reads
`bootMs` 4.5 ms. `splitlifecycle` 2 of 2 (reopened 517.6 ms after a mid-turn kill, 102.9 ms idle); `splitprobe` 1 of 1
(main 200, child 201 for all 11 minutes, the ruled +1). `perf` 6 of 6: `bootMs` medians of 5, source 1,067.7 ms,
bytecode 858.5 ms, preinstalled 512.2 ms (`runtime_spawn` about 118 ms of each). `scripts/test.sh` passed at 5b4044a in
36m26s with the Flutter and Android steps and `PIDROID_REQUIRE_AUDIT=1`: runtime-js 307, workspace 1871 passed (6
skipped), remote-runtime pass 128 passed (2 skipped), Flutter 480 passed. `scripts/emulator-release.sh --update` passed in 16m08s on the restore-state path: `update_check` read back the conversation, the sealed secret and the grant (core `running`), the release n and n+1 showed Home, key B was refused. A first `ui` attempt ended before
any test when run.cloud answered `api_origin_unavailable` (HTTP 524) to the emulator create; nothing was created.
Before (2026-12-08, run.cloud API 36, the Anytype MCP phase end, Task 10): `ui` 38 of 38 (failed=0, expected=38) at
a5ad50a in 15m59s with the build, all 20 drives OK; J47 (`anytype_fake`, the in-APK fake bridge) passes in 24.4 s (its
call after the port move logs the raw `Connection refused` harness text, a known limit). `all` 48 of 48 (failed=0) at
a5ad50a in 4m55s with the build. `scripts/test.sh` passed at a5ad50a (about 30 minutes) with the Flutter and Android
steps and `PIDROID_REQUIRE_AUDIT=1`: workspace 1799 passed, remote-runtime pass 98 passed, Flutter 461 passed. The
agent-driven run against the real Anytype fork (`0.50.4-garyp.3`, x86_64, local-only account) passed: Add Anytype,
Anytype's consent, `Connected · 8 tools`, `spaces`, `create` (`PiDroid check 2026-12-08`, one card), `find` and `read`
(no card: the server marks `spaces`, `find`, `read` and `describe` read-only), then a revoke in Anytype's Connected
apps gave `approval-needed` and the Inbox notice (records: the Anytype phase's rulings file).
Before (2026-12-07, run.cloud API 36, plan 2i Task 11, the phase end): `ui` 37 of 37 (failed=0, expected=37) at
f2b5c90 in 14m26s with the build (12m07s from the first drive to the last), all 19 drives OK, longest gap between test
lines 37 s; J1 (`set_key_boots`), J37 (`provider_second_builtin`), J38 (`provider_custom_keyless`), J46
(`provider_shared_origin`, 35.4 s), J42 (`sign_in_openrouter`), J43 (`sign_in_chatgpt`) and J45 (`sign_out_both`)
pass. `all` 45 of 45 (failed=0) at f2b5c90 in 3m56s, both drives OK, every suite's tests passed, longest gap 9 s,
`kill_resume_via_alarm` kill to answered 18,793 ms. `perf` 5 of 5: `bootMs` medians of 5, bytecode 753.4 ms,
pre-installed 389.4 ms, source 947.2 ms. `scripts/test.sh` passed at 4cf70bc (20m32s) with the Flutter and Android
steps. Earlier `ui` runs of the task failed on test faults, fixed in the test only: `journeyRows` skipped rows whose
`modelCount` was 0, but the agent lists only the providers it has, so every unkeyed row reads 0 (J1 found no row,
then J37 no row B; 5eeebf4, 0820324), and the suite still expected 36 tests (f2b5c90). J40 stays out of the suite.
Before (2026-12-07, run.cloud API 36, after the journey audit; d0a2392's code): `ui` 36 of 36 (failed=0,
expected=36) in 838 s with the build (11m39s on the device), all 19 drives OK, longest gap between test lines 28 s
(`sign_out_both`); `all` 45 of 45 (failed=0) at 3a56169's code in 239 s with an incremental build, longest gap 11 s,
`kill_resume_via_alarm` kill to answered 18,788 ms (the alarm 8.0 s after the kill; 68,775 ms with the release
heartbeat). The same day's `ui` 53 of 53 before the audit's cleanup took 1,122 s with the build.
Before (2026-12-07, run.cloud API 36, plan 2h Task 14, the phase end): `ui` 53 of 53 (failed=0, expected=53) at
acf495d, 30m04s with the build (about 16 minutes on the device), all 23 drives OK; J1 (`set_key_boots`), J22, J37–J41
and J42–J45 (`sign_in_openrouter`, `sign_in_chatgpt`, `sign_in_expired_again`, `sign_out_both`) pass. `all` 45 of 45
(failed=0) at acf495d in 4m51s, both drives OK, `lifecycle/signInService` included. `perf` 5 of 5: `bootMs` medians of
5, bytecode 756.1 ms, pre-installed 391.1 ms, source 947.5 ms. `scripts/test.sh` passed at dbae0ff (18m49s) and, after
the MCP fix, at 8ebbd75 (acf495d's code; 19m49s) with the Flutter and Android steps; `dist/agent/` 7,238,924 bytes in 35
modules (entry 4,149,943). Browser `com.android.chrome` 133.0.6943.137 (the Custom Tabs provider). Earlier runs of the
task: J44 left the required picker open (it is not dismissible; `Cancel` now closes it, efa4761), J44 read OpenAI's
status before scrolling to it (e4429f6), J45 looked for the drawer on Providers (a124454) and its second Send hit the
refusal's snackbar (acf495d); J32 twice kept `Connected · 0 tools`, because a recorded `tools/list` page did not
notify Settings (product fix 5fc1069). One run was lost to a container restart and re-run.
Before (2026-12-06/07, run.cloud API 36, plan 2g Task 17, the phase end): `ui` 49 of 49 (failed=0, expected=49)
at 2dec854 in 14m27s, all 18 drives OK; J1 (`set_key_boots`), J22 and J37–J41 (`provider_second_builtin`,
`provider_custom_keyless`, `provider_no_fallback`, `provider_custom_rules`, `provider_custom_only`) pass; rows A
`ant-ling`, B `baseten`. `all` 44 of 44 (failed=0) at 8b33957 in 4m43s, both drives OK. `perf` 5 of 5: `bootMs`
medians of 5, bytecode 749.5 ms, pre-installed 397.4 ms, source 917.0 ms. `scripts/test.sh` passed at 8b33957 (15m30s)
with the Flutter and Android steps; `dist/agent/` 7,236,874 bytes in 35 modules (entry 4,147,893). Earlier runs of
the task: two `ui` runs stopped at drive 14 on the known J9 `plan.txt` picker flake (both on emulators whose picker
laid out wider: `Show roots` at x 0.055, not 0.068) and passed unchanged on re-run. J37–J41 failed on their first
emulator runs: `tap`'s `ensureVisible` leaves a list scrolled with the tapped row at its top, and `scrollTo` only
scrolled forward, so a row above the screen (Settings → Providers after Budgets, the Default model tile, Ant Ling and
`lan` on Providers) was never found; `scrollTo` now starts from the list's top and J39/J41 scroll to those rows
(5478253, 23de617, 2dec854). The first `all` run got 36 of 44: since 2g a fresh install shows no conversation (no
default model, C5), so the turn self-tests failed with `no conversation is shown`; `storeTestKey` now opens one on
the keyed row (debug op `ensureConversation`, 8b33957). `scripts/test.sh`'s first run failed once in
`skills::app_publishes_skills_and_test_hook_approves`, a race with the boot scan (cc8cd12).
Before (2026-12-06, run.cloud API 36, plan 2f Task 10, at 56b2ab5): `ui` 44 of 44 (failed=0, expected=44), all 18
drives OK, J34, J35 and J36 pass; its first run stopped at drive 14 on the known J9 picker flake and was re-run once.
`all` 44 of 44 (failed=0), both drives OK. `scripts/test.sh` passed with the Flutter and Android steps.
Before (2026-12-06, run.cloud API 36, plan 2f Task 8): `ui` 44 of 44 (failed=0, expected=44), all 18 drives OK;
J29, J31, J35 (`conversation_save_markdown`, its first run) and J36 (`pi_package_import`) pass. The task's
first run got 42 of 44: J31 and J36 timed out looking for a skill's row in Settings → Skills, which the new
Import caption row had pushed below the screen (the list builds only the rows on screen); both now scroll
to the row (`skillRowWithChip`). In that run J36's review, Import (both items `Imported`) and Done had
already passed. Before (2026-12-05, run.cloud API 36, plan 2f Task 3): `ui` 42 of 42 (failed=0, expected=42),
J28 and J34 (`skill_invoke_from_composer`, `prompt_template_use`) pass. Earlier runs of the task: one
ended at J9's flaky `plan.txt` pick (DRIVE 14) and run.cloud then ended the idle session; one got
41 of 42, J34 answered `Probe missing` because the mock's `pidroid-probe-user:` needle ran to the end
of the line and so held the template's added `(J34-EXPANDED)` (the needle now ends at the first
whitespace). Before (2026-12-05, run.cloud API 36, plan 2e Task 10, after the final fix wave): `ui` 41 of 41
(failed=0, expected=41) in one run of 11m26s, all drives OK, J32 and J33 pass (J33 now checks that
Delete clears the unreachable notice); `all` 44 of 44 (failed=0) in 4m34s; no infra reruns.
Before (2026-12-05, plan 2e Task 8): `ui` 41 of 41 (failed=0, expected=41) in
one run of about 10 minutes, all 15 drives OK; J32 and J33 (`mcp_server_add_and_call`,
`mcp_server_unreachable`) pass. Earlier runs of the task: one ended in J29's picker (a lost
`Downloads` node, then run.cloud ended the idle session) after `set_key_boots` failed because the
new `MCP servers` row pushed `Diagnostics` below the screen (the test now scrolls to it); one got
39 of 41, J32 and J33 failing in a Back during a route transition (two Back buttons on screen;
the MCP journeys now wait for each transition to end). Before (2026-12-04, plan 2d Task 9): `ui` 39 of 39 (failed=0, expected=39) in
one run of 11m41s, all 16 drives OK, J28–J31 (`skill_invoke_from_composer`, `skill_import_review`,
`skill_propose_add`, `extension_skill_install`) pass; `all` 44 of 44 (failed=0) in 4m42s, no infra
reruns. Before (plan 2d Task 7): `ui` 39 of 39 in one run, no drive
failed; J31 passes. The first Task 7 run did not start (run.cloud's create answered 524). The
second failed only in J31: its probe needle holds a path, and Android's org.json writes every `/`
as `\/`, so the mock now reads `\/` back as `/` before it looks. Before (2026-12-04, plan 2d
Task 6): `ui` 40 of 40 in one run, all 18 drives
OK; J30 passes. Earlier runs of Task 6 failed only in J30, because the APK carried another
worktree's agent bundle without `propose_skill` ("Tool propose_skill is not available"). Worktrees
sharing `core/target` get the same build-script output dir, and its `rerun-if-changed` named the
other tree's `agent.mjs`. Touching `core/pidroid-core/build.rs` reran the script. One run did not
start: run.cloud's create answered 524. Before (2026-12-04, plan 2d Task 5): `ui` 39 of 39 in one
run, all 18 drives OK; J28 and J29 pass. Earlier runs of Task 5 failed only in J29's own test (fixed there: Back to
Settings before the drawer, the review route gone before Back, a probe needle without `</`, which
the mock's org.json writes as `<\/`) and once in a flaky `plan.txt` pick (DRIVE 16, passed on the
rerun). Chasing J29 found on the desktop that the watch missed an import, so `skillsChanged`
now rescans (`skills.rs` `imported_skill_reaches_next_turn`). Before
(2026-12-03, app-test fix-ups final fix wave): `ui` 37 of 37 in one
run, all 17 drives OK, on the final code (Deny on a card is Once unless a duration is picked; every
re-create reaches Home's pins; the "Removed" line; J10c's update block written
`surface("tracker", update=true)`); J3, J8, J8b, J8c and J10c pass. Before (2026-12-03, app-test
fix-ups Task 7): `ui` run 1 got 35 of 37: two
waits in the tests failed (J10c read its answer from the chat while Home was shown; J21 did not
scroll the drawer back up to a row above the ones it had passed), both fixed in the test. Run 2
got 37 of 37 with `RENDER_HISTORY_BYTES` at 256 KiB, and run 3 got 37 of 37 at 128 KiB on the
final code; both with all 17 drives OK (new: J27 `tool_row_and_thinking`, J8c
`web_subdomain_grant_redirect`, J10c `surface_updates_in_place`; J3, J8, J8b, J23, J24 and J26 on
the new card; J9 passed both times). Before the cap change: `all` 44 of 44 (`core` 10 of 10,
`lifecycle` 8 of 8) and `perf` 5 of 5 (`render_history`: rebuild 447 ms for 1 render of 64,758
bytes, 943 ms for 2, 1,881 ms for 4, 3,811 ms for 8; the 32 KiB parse 727 to 801 ms). Before (2026-12-03, plan
2c Task 11 fix round 1): `ui` 34 of 34 in one
run, all 17 drives OK (J24 `codemode_card_in_chat`, J26 `extension_fetch_card`, and J9 with the
5 s wait after each pick); `core` 10 of 10; `lifecycle` 8 of 8 (J25 `codemode_kill_replay` with
nothing keeping the process awake: closed 801 ms after the card). Earlier that day J9 failed
4 runs of 4 on the task's build and 1 of 1 at the commit before it ("plan.txt still shows after
3 taps"): in 3 of them the driver had picked the HEIC twice, which the 5 s wait ended; in the
first run with the wait, `plan.txt` still did not pick, so the picker part looks flaky. Before (2026-12-02, after the single-path
approvals, Task 11 and its fix round): `ui` 32 of 32 pass in one run, all 17 drives OK (J8b with the hop's card and the
local-network card; J4 with "Allow site for 1 hour", its actions by `press`); `notify` 5 of 5
pass. Before, after the UX batch: `ui` 32 of 32, `all`
41 of 41; 2026-11-28, `ui` 25 of 25, `all` 38 of 38.

| Journey | Before | After (test) |
|---|---|---|
| J1 First run, provider | fully: `ui:set_key_boots` | `ui:set_key_boots` (phase 2g: Settings → Providers → **A**, Chat's hint, the required picker's first pick, the default) |
| J2 Chat a turn | fully: `ui:approval_inline_allow_once`, `ui:new_conversation_isolated` (answers shown) | same |
| J3 Card: Allow once / Always / Deny | partly: Allow once only (`ui:approval_inline_allow_once`) | `ui:approval_inline_allow_once`, `ui:approval_always_and_revoke`, `ui:shared_folder` (Deny on a write card); `ui:approval_deny_inline` left (journey audit 2026-12-07): `approval_card_test.dart` `deny_is_once_unless_duration_picked`, `approvals.rs` |
| J4 Notification approvals | partly: `all/notify` builds the actions and answers through a fresh `ApprovalReceiver` intent; no shade, no turn from the background | `ui:approval_from_notification` (the shade's Allow once, tap → Inbox); the JVM `ApprovalActionTest` (every action's answer); `all/notify` `approvalActionsRequireUnlock` (the three actions) |
| J5 Inbox approval | not (only the empty Inbox: `ui:inbox_empty_after_answer`) | `ui:approval_always_and_revoke` (badge, Inbox card, `Nothing needs you.`), `ui:approval_from_notification`; `ui:inbox_empty_after_answer` left (journey audit 2026-12-07): `inbox_test.dart` |
| J6 `/files` ls/find/grep | partly: grep (`ui:new_conversation_isolated`) | `ui:new_conversation_isolated` (grep), `ui:shared_folder` (ls, grep); `ui:files_search` left (journey audit 2026-12-07): `fs_search.rs` `grep_finds_in_files` and the rest of that file |
| J7 `/shared` folder | partly: `all/saf` (core and provider, no picker or Folders page) | `ui:shared_folder` |
| J8 web_fetch HTML | not on the emulator (`all/html` converts directly; desktop `web_fetch.rs`) | `ui:web_fetch_html` (Once, Allow page; then J23 and J8b's site grant in the same journey) |
| J8b Site grant, redirect | not (desktop `web_fetch.rs`) | `ui:web_fetch_html` (Allow site, 1 hour: no second card, the next fetch asks nothing; the hop's target already holds J23's page grant). `ui:web_site_grant_and_redirect` left (journey audit 2026-12-07): the hop's card, the local-network card are `web_fetch.rs` `page_once_redirect_asks_for_hop`, `site_once_covers_same_origin_redirect`, `redirect_to_private_literal_asks_local_card` and `approval_card_test.dart` `page_card_buttons`, `local_network_once_or_deny` |
| J8c Site and subdomains, redirect | not (new in the app-test fix-ups; desktop `web_fetch.rs` and the broker's PSL tests) | desktop and widget only (journey audit 2026-12-07): `web_fetch.rs`/`broker.rs` `subdomain_grant_*`, `approval_card_test.dart` `subdomain_button_hidden_without_domain`, `card_shows_full_url_once` |
| J9 Attachments | not on the emulator (`all/images` prepares images directly) | `ui:attachments_pick_and_send` (a photo and a text file); HEIC: `all/images` `image_heif_avif`, `PlatformImagesTest.kt` (journey audit 2026-12-07) |
| J10 render_ui, pin, actions | fully: `ui:render_ui_inline_and_pin`, `ui:home_action_starts_turn` | same; J10c update in place: `ui:surface_updates_in_place`. J10b (`ui:surface_checkbox_toggles`) left (journey audit 2026-12-07): `inline_surface_test.dart` `inline_surface_state_survives_rows_below`, `conversation_test.dart` `long_user_message_scrolls_the_feed` (new) |
| J10c Update in place, chat and Home | not (new in the app-test fix-ups; desktop `render_ui.rs` `render_ui_update_reaches_pin`) | `ui:surface_updates_in_place` |
| J11 Link card | partly: Robolectric `DeviceProviderTest.openBuildsViewIntent` (the intent only; it left `all` in the on-device slimming) | `ui:surface_link` (Allow once opens it); Deny: `open_url.rs` `deny_opens_nothing_and_asks_again` (new), `approval_card_test.dart` (journey audit 2026-12-07) |
| J12 Share | partly: Robolectric `DeviceProviderTest.shareBuildsChooser`, `backgroundPostsNotification` (no turn, no card) | `ui:share_text` |
| J13 Agent notification | partly: Robolectric `DeviceProviderTest.notifyOpensConversation` (the intent only) | `ui:notify_opens_conversation` |
| J14 Conversations | partly: new and switch (`ui:new_conversation_isolated`) | `ui:new_conversation_isolated`, `ui:conversations_manage` |
| J15 Failed run, Retry | not (desktop `retry.rs` only) | `ui:failed_run_retry` (conversation Retry); the Inbox notice of a crashed run stays desktop-only (`retry.rs`) |
| J16 Instructions | partly: saved only (`ui:instructions_saved`) | `ui:instructions_saved_and_reach_model` (saved, reopened, then the next request carries them) |
| J17 Budgets, permissions, activity | partly: `ui:budget_roundtrip`, `ui:activity_lists_answer` | `ui:approval_always_and_revoke` (Permissions, then Activity), `ui:budget_limit_and_count` (the limit saved and read back, the day's requests counted; was `ui:budget_roundtrip` and `ui:budget_counts_requests`) (journey audit 2026-12-07) |
| J18 Export and restore | partly: `all/restore` `export_inspect_restore` (core and the restore screen with a debug passphrase; no Backup page or pickers) | `ui:export_restore` (and `all/restore`) |
| J19 Killed mid-turn | fully (native): `all/lifecycle` `kill_resume_via_alarm` | same |
| J20 User Stop | not (`--after-terminate` only records the exit reason) | `all/lifecycle` `user_stop_pauses` |
| J21 Drawer navigation | not (new in the UX batch) | every journey navigates through the drawer (`goTo`); Back with the drawer: `ui:conversations_manage`. `ui:drawer_navigation` left (journey audit 2026-12-07): `shell_test.dart` `drawer_has_destinations_and_conversations`, `drawer_row_opens_conversation` |
| J22 Model picker, status row, default | not (new in the UX batch) | `ui:model_picker_reaches_model`, `ui:settings_default_model`; a dropped model (`ui:model_unavailable_requires_pick`) left (journey audit 2026-12-07): `models.rs` `unavailable_conversation_model_needs_a_pick`, `model_picker_test.dart` `submit_model_unavailable_requires_pick` |
| J23 Permission request, fetch | not (desktop `web_fetch.rs`) | `ui:web_fetch_html` (its middle part; was `ui:request_grant_then_fetch`) (journey audit 2026-12-07) |
| J24 Codemode card in the chat | not (new in plan 2c; desktop `codemode.rs`) | `ui:codemode_card_in_chat` |
| J25 Codemode waits, stops, resumes | not (new in plan 2c; desktop `kill_while_parked_replays_after_answer`) | `all/lifecycle` `codemode_kill_replay` |
| J26 Extension fetch card | not (new in plan 2c; desktop `ext_web_fetch_copy.rs`) | `ui:extension_fetch_card` (the plain fetch's card); its redirect hop: `ext_web_fetch_copy.rs` `extension_copy_of_web_fetch_matches_builtin` (journey audit 2026-12-07) |
| J27 Expanded tool row | not (new in the app-test fix-ups; widget tests) | widget only (journey audit 2026-12-07): `conversation_test.dart` `expanded_row_shows_full_name_and_args` (was `ui:tool_row_and_thinking`); thinking: desktop `thinking_shows_in_feed` |
| J28 Skill from the composer | not (new in plan 2d; desktop `skills.rs` `invocation_*`, widget tests in `composer_test.dart`) | `ui:skill_invoke_from_composer` |
| J29 Import, review, on | not (new in plan 2d; desktop `skills_import.rs`, widget tests in `skills_page_test.dart`) | `ui:skill_import_review` (import, review, On, the probe); the edit, `Changed since review` and the re-review: `skills.rs` `changed_skill_unlisted_next_request`, `rewritten_and_reapproved_skill_lists_new_text`, `skills_page_test.dart` `skills_page_states_and_actions` (journey audit 2026-12-07) |
| J30 Agent proposes a skill, Add | not (new in plan 2d; desktop `skills_propose.rs`, widget tests in `skill_card_test.dart`) | `ui:skill_propose_add` |
| J31 An extension brings a skill | not (new in plan 2d; desktop `ext_skills.rs`, widget tests in `review_card_test.dart`) | `ui:extension_skill_install` (install from the Inbox, the skill listed); reading, the refused write and the Skills row: `ext_skills.rs` `read_installed_extension_and_write_refused`, `skills_page_test.dart` `skills_page_extension_skill_rows` (journey audit 2026-12-07) |
| J32 Add an MCP server and use its tools | not (new in plan 2e; desktop `mcp_http.rs`, widget tests in `mcp_servers_page_test.dart`) | `ui:mcp_server_add_and_call`; the call count and the token kept from the model: `mcp_http.rs` `token_reaches_server_never_js` (journey audit 2026-12-07) |
| J33 An MCP server that is down | not (new in plan 2e; desktop `mcp_http.rs`, widget tests in `mcp_servers_page_test.dart`) | desktop and widget only (journey audit 2026-12-07): `mcp_http.rs` `unreachable_server_does_not_block_conversation`, `turning_off_or_removing_dismisses_unreachable_notice`, `mcp_servers_page_test.dart` `lists_states_and_tools`, `delete_confirms` (was `ui:mcp_server_unreachable`) |
| J34 Make a prompt and use it | not (new in plan 2f; desktop `templates.rs`, widget tests in `composer_test.dart`) | `ui:prompt_template_use` |
| J35 Save a conversation as Markdown | not (new in plan 2f; desktop `export_markdown.rs`, widget tests in `shell_test.dart`) | `ui:conversation_save_markdown` |
| J36 Import a Pi package | not (new in plan 2f; desktop `package_import.rs`, widget tests in `package_review_page_test.dart`) | `ui:pi_package_import` |
| J37 A second built-in key | not (new in plan 2g; desktop `providers_*.rs`, widget tests in `providers_page_test.dart`, `custom_provider_page_test.dart`, `model_picker_test.dart`) | `ui:provider_second_builtin` |
| J38 A keyless local provider | not (new in plan 2g; desktop `providers_*.rs`, widget tests in `providers_page_test.dart`, `custom_provider_page_test.dart`, `model_picker_test.dart`) | `ui:provider_custom_keyless` |
| J39 A provider loses its key: no fallback | not (new in plan 2g; desktop `providers_*.rs`, widget tests in `providers_page_test.dart`, `custom_provider_page_test.dart`, `model_picker_test.dart`) | desktop and widget only (journey audit 2026-12-07): `models.rs` `unavailable_default_needs_a_pick`, `providers_runtime.rs` `key_removed_mid_turn_fails_next_hop`, `model_picker_test.dart` `new_conversation_model_unavailable_requires_pick`, `required_picker_is_required`; the no-key picker end to end: `ui:sign_out_both` (was `ui:provider_no_fallback`) |
| J40 Custom provider rules | not (new in plan 2g; desktop `providers_*.rs`, widget tests in `providers_page_test.dart`, `custom_provider_page_test.dart`, `model_picker_test.dart`) | desktop and widget only (journey audit 2026-12-07): `providers_config.rs` `save_errors`, `shared_origin_rules`, `providers_runtime.rs` `widened_ids_round_trip`, `custom_provider_page_test.dart` `save_error_keeps_form` (was `ui:provider_custom_rules`) |
| J41 No built-in key at all | not (new in plan 2g; desktop `providers_*.rs`, widget tests in `providers_page_test.dart`, `custom_provider_page_test.dart`, `model_picker_test.dart`) | desktop and widget only (journey audit 2026-12-07): `providers_runtime.rs` `boot_gate`, `provider_neutrality`, `model_picker_test.dart`; after the restore `ui:export_restore` runs on J38's keyless `lan` (was `ui:provider_custom_only`) |
| J42 Sign in with OpenRouter | not (new in plan 2h; desktop `signin_*.rs`, widget tests `providers_page_test.dart`, `sign_in_sheet_test.dart`) | `ui:sign_in_openrouter` |
| J43 Sign in with ChatGPT | not (new in plan 2h; desktop `signin_*.rs`, widget tests `providers_page_test.dart`, `sign_in_sheet_test.dart`) | `ui:sign_in_chatgpt`; cancelling from the waiting sheet: `signin_app.rs` `cancel_ends_and_frees_port`, `sign_in_sheet_test.dart` `waiting_text_and_cancel` (journey audit 2026-12-07) |
| J44 A sign-in that expires again | not (new in plan 2h; desktop `signin_*.rs`, widget tests `providers_page_test.dart`, `sign_in_sheet_test.dart`) | desktop and widget only (journey audit 2026-12-07): `signin_refresh.rs` `invalid_grant_expires`, `under_margin_refreshes_first`, `model_picker_test.dart` `sign_in_again_reason`, `providers_page_test.dart` `method_rows_per_status` (was `ui:sign_in_expired_again`) |
| J45 Sign out of both | not (new in plan 2h; desktop `signin_*.rs`, widget tests `providers_page_test.dart`, `sign_in_sheet_test.dart`) | `ui:sign_out_both` |
| J46 Two built-in providers on one address | not (new in plan 2i; desktop `egress_routes.rs`, `providers_runtime.rs`) | `ui:provider_shared_origin` |
| J47 Anytype through the in-APK fake bridge | not (new in the Anytype phase; desktop `anytype.rs`, `mcp_egress.rs`, widget tests in `anytype_test.dart`) | `ui:anytype_fake`; the real Anytype app: phase-end agent-driven run |
| J48 Sign in to an MCP server, and renew the token | not (new in Phase 5; desktop `signin_mcp_*.rs`, `adversarial_oauth.rs`, widget tests `mcp_servers_page_test.dart`, `sign_in_sheet_test.dart`) | `ui:mcp_sign_in_and_renew` |
| J49 An MCP server that needs a sign-in, from the Inbox | not (new in Phase 5; desktop `ui_inbox.rs`, widget tests `notice_card_test.dart`, `sign_in_sheet_test.dart`) | `ui:mcp_needs_sign_in_from_inbox` |
| J50 Allow for this conversation | not (new in Phase 6a; desktop grant tests, widget tests `approval_card_test.dart`, `grants_page_test.dart`) | `ui:allow_for_this_conversation` |
| J51 Turn on the calendar in Settings | not (new in Phase 6b; widget tests `device_access_page_test.dart`) | `ui:calendar_turn_on_in_settings` |
| J52 A day of the calendar, through the picker | not (new in Phase 6b; desktop picker and device tests, widget tests `approval_card_test.dart`; `all/calendar`) | `ui:calendar_day_with_picker` |
| J54 A chart follows a slider | not (new with the charts catalog; no native part) | `ui:chart_slider_live`; widget: `test/charts/charts_catalog_test.dart` `slider_drag_moves_the_curve_with_no_message_sent` |
| J53 Search the calendar and read one event | not (new in Phase 6b; desktop device tests; `all/calendar`) | `ui:calendar_search_and_event` |
| J55 The assistant changes a line of PiDroid's own code | not (new in Phase 7; desktop `source_edit.rs`, `source_card.rs`, `source_install.rs`, widget test `source_card_test.dart`) | `ui:edit_builtin` |
| J56 An edit that does not build never gets a card | not (new in Phase 7; desktop `candidate.rs` `syntax_error_never_reaches_smoke`, `source_edit.rs`) | `ui:broken_edit` |
| J57 A change that loops at load falls back to the original code | not (new in Phase 7; desktop `source_install.rs` `looping_module_overlay_ends_on_the_base_with_an_inbox_item`) | `ui:looping_edit_watchdog` (hook: debug ops `sourceLoopInstall`, `sourceRestartAgent`); timing: `ui:cold_start_timing` |
| J68 A set-aside version is tried again | not (new with the retry; desktop `jsbuild/retry.rs` tests) | `ui:set_aside_retry` (hook: debug op `sourceSetAside`) |
| J69 A question from the notification | not (desktop `ui_runs.rs` answers a question; Robolectric `notify/AskNotifierTest`) | `ui:question_from_notification` |
| J70 A proposed extension from the notification | not (desktop `ext_propose.rs` follows what the platform is told; Robolectric `notify/AskNotifierTest`) | `ui:review_from_notification` |
| J58 A reminder fires in the background | not (new with the `schedule` built-in; JS tests `runtime-js/test/schedule.test.mjs`, widget test `actions_test.dart`) | `ui:schedule_reminder_fires` |
| J59 A remind-then-act schedule delivers its prompt on the tap | not (new with the `schedule` built-in; JS tests `runtime-js/test/schedule.test.mjs`) | `ui:schedule_on_open_tap_delivers` |
| J60 A reminder survives the app being killed before it is due | not (new with the `schedule` built-in) | `all/lifecycle` `schedule_survives_kill` |
| J61 A reminder fires under the awake cap's pause | not (new with the `schedule` built-in; desktop `app.rs` awake cap tests, `schedule.test.mjs`) | `ui:schedule_fires_under_awake_pause` |
| J62 A cancelled reminder never fires | not (new with the `schedule` built-in; JS tests `runtime-js/test/schedule.test.mjs`) | `ui:schedule_cancel_stays_silent` |
| J63 The status row's model segment | not (new in Phase 8; JS `status-line.test.mjs`, widget tests `ui_slots_test.dart`, `shell_test.dart`) | `ui:status_line_extension`; picking a model: `ui:model_picker_reaches_model` |
| J64 An extension's command asks the user, across a force stop | not (new in Phase 8; desktop `ui_runs.rs`, JS `ext-run.test.mjs`, widget tests `composer_test.dart`, `run_row_test.dart`, `ui_slots_test.dart`, `shell_test.dart`) | `ui:extension_command_dialog` (driver: `terminate`, `launch`) |
| J65 A tap on an extension's widget, with no model turn | not (new in Phase 8; desktop `ui_slots.rs`, the `plan-notes` example's own tests) | `ui:slot_tap_on_action` |
| J66 The agent moves and deletes files | not (new with the `delete` and `move` tools; `runtime-js/test/fs-tools.test.mjs`, desktop `vfs.rs`) | `ui:delete_and_move_files` |
| J67 The assistant shares a change to PiDroid's own code | not (new; JS `git.test.mjs`, desktop `git_tool.rs`) | `ui:share_own_change` (needs the mock GitHub and tunnel) |

### Run notes

- Taps go to accessibility nodes the driver finds by label. Two run.cloud quirks are handled in
  the script: a dialog window reports its own size as the screen (taps are normalized to the
  display size read at launch), and the restore screen reports bounds under its action
  bar (it is driven by keyboard focus, `focus`/`key`, instead of taps).
- A drive that waits while the app is in the background can meet Android's cached-app freezer
  (`ActivityManager: freezing … app.pidroid.debug`); an approval notification was once missing
  from the shade that way. A rerun passed.
- A notification action tap landed on the wrong button twice ("Deny" answered as "Allow once",
  2026-12-02), the second time even with the tap waiting for a still center and re-reading it.
  The shade's actions are now driven by `press`: Tab until the accessibility focus is on the node
  with that label, then Enter, so no coordinate is involved.
- Picker taps were lost a few times (2026-12-02: the folder picker's ALLOW and SAVE, the photo
  picker's Done, a DocumentsUI file): the app logged nothing more and run.cloud ended the idle
  session after 10 minutes. Picker buttons now use `press` too; a picked file uses `pick`, which
  checks that the picker's node went away and aims again from a fresh read if not (at most 3 taps).
- A log follower once stalled without ending (no line for 23 minutes after a re-follow). The script
  now restarts a follower that wrote nothing for 45 s, and every re-follow takes `--tail 1000` so
  nothing logged in between is lost.
- The restore screen's passphrase was once never accepted (2026-12-02, all three tries): a
  password field focused by Tab can keep its cursor at the start, so the 30 Backspaces deleted
  nothing and the retyped passphrase joined the old text. `passphrase` now empties the field with
  Ctrl+A, Backspace (reproduced and checked by hand on the emulator).
- A system "Application Error: com.google.android.bluetooth" dialog once held the focus, and the
  Back meant to close the app's drawer closed it instead (`conversations_manage`, 2026-12-02). The
  script now closes such a dialog of another app ("… keeps stopping", "… isn't responding": Close
  app, else Wait) before each drive command that sends input, and logs it. A dialog naming
  PiDroid (its own crash or ANR) is never closed: the drive fails with `DRIVE-FAIL <n>: PiDroid's
  own error dialog is showing: …`.

### Not automated on run.cloud (owner's Pixel checklist, `ui/android/README.md`)

- A real-key turn (items 8, 26), StrongBox and the device build (1, 9), Doze, reboot and the Task
  Manager's own Stop button (2–4, 11): no real key or adb on run.cloud.
- Notification actions on a **locked** device (the unlock prompt) and the lock-screen text (25):
  the emulator has no lock set, so the shade test covers the unlocked path only.
- A share or link answered from the lock screen (28): needs a locked device.
- A HEIC straight from the photo picker (33): run.cloud's `upload-media` takes JPEG, PNG and MP4
  only; the emulator prepares a HEIC directly (`all/images` `image_heif_avif`), and since the
  journey audit of 2026-12-07 J9 picks no HEIC. A camera HEIC/AVIF and a 50 MP HEIC stay on the
  Pixel.
- Process death while a picker is up (21) and rotation during a restore (13).
- An Inbox `RunFailed` notice from a crashed run: needs four runtime crashes mid-stream; covered on
  the desktop by `core/pidroid-core/tests/retry.rs` (and the Retry button by widget tests).
