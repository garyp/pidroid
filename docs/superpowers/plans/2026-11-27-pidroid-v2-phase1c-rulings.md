# Plan 1c — rulings and owner decisions made during execution

Every decision recorded in the plan 1c execution ledger, in order. Owner decisions are marked Owner. Each says what it costs if wrong where recorded.

- Owner 2026-11-26: yes to all 5 plan decisions — move android/ to ui/android/; young pins (a2ui_flutter 0.5.0, a2ui_core 0.9.0, Flutter 3.50.1) OK; Flutter's AndroidX deps OK; AGP compat: try workaround then stop for owner; 1d deferrals (surfaces write/Pin, tool views, multi-conversation) OK.
- Owner 2026-11-26: Jetpack (AndroidX) freely and preferred over hand-rolled; ask before other third-party libs unless de facto Android standard (Okio, Retrofit, OkHttp) — recorded in CLAUDE.md. Review existing code for Jetpack opportunities (dispatched a06a6a55a8d27b13b).
- Owner 2026-11-26: flutter_markdown_plus 1.0.12 approved.
- Ruling J1: Task 1 rewrites RestoreActivity as ComponentActivity + ViewModel (activity 1.13.0, lifecycle-viewmodel 2.11.1) with OnBackPressedCallback — fixes rotation-during-restore hazard — cost: two AndroidX deps.
- Ruling J2: Task 5 uses FlutterFragmentActivity and ActivityResult contracts for pickers and the POST_NOTIFICATIONS request (owner prefers Jetpack) — cost: fragment dep (Flutter likely brings it anyway).
- Ruling J3: export asks for the passphrase after the save picker returns (no in-memory passphrase across the picker) — fixes silent export drop on process death.
- Ruling J4: use core-ktx SharedPreferences.edit(commit=true){} and ProcessLifecycleOwner (lifecycle-process 2.11.1) for the notification foreground flag in 1c where those files are touched — cost: small deps.
- Owner 2026-11-26: Flutter/Dart and Rust — use widely used third-party packages rather than reinventing; ask before lesser-known ones (CLAUDE.md updated).
- Owner asked for a Rust (and JS bundle) third-party package review of existing code: dispatched a75989e91bd83ce48.
- Ruling P1: accept every C1–C16 and R1–R4 suggestion in preflight.md as written (incl. debug-only recreate() deep link for C13; device-build Pixel check via restoring a debug-made backup for C16; cap tool output in JS too for R1).
- Ruling P2: G1 — Global Constraints follow CLAUDE.md's dependency policy (Jetpack freely; Flutter/Rust widely used packages); drop "nothing else added".
- Ruling P3: S1 user rows render through SafeMarkdown too; S2 accept Inbox-notice grant (record as 1c-R13) — cost: broad grant one tap from Inbox; S3 accept Remove = reset with no writer in 1c; S4 faulted-task Retry deferred to 1d — cost: faulted task visible only as runFailure in Chat; S5 A2UI conformance fixtures deferred to 1d with render_ui; S6 accept theme color (trust from the frame).
- Ruling P4: simplifications accepted — drop the second 100 ms throttle; MainActivity extends FlutterFragmentActivity with Activity Result API (also J2); intl DateFormat; std floor_char_boundary. Keep the hand-written MethodChannel instead of pigeon — tiny channel, one fewer codegen — cost: manual type sync on a few methods.
- Ruling P5: apply J1–J4 to the plan text.
- Ruling D1: one refactor task "Task 0 (deps)" before 1c Task 1 adopts: tempfile for export staging and 0700 inspect staging; std floor_char_boundary; serde derive for hand-picked JSON args; clap 4 for the CLI; ipnet for SSRF prefix tables (block list and embedded-v4 logic stay ours); rustix for flock/geteuid/clock_gettime (removes unsafe); walkdir for export walks; form_urlencoded for URLSearchParams natives; time for civil_from_days; rpassword for the CLI passphrase prompt (widely used); housekeeping (drop unused uuid, dedupe normalize_path and now_ms). @ungap/structured-clone for structuredClone (current one breaks on cycles/shared refs), which needs globals.js to go through esbuild — do it if the build step stays simple, else fix the hand-written clone and note it.
- Ruling D2: keep hand-written where packages weaken security or rulings (path rules, localtime_r offset, secrets atomic write, watch diff, boundary codec, Web API shims) — per review.
- Owner question pending: FormatJS Intl polyfill (default: don't — size and parse time).
- Owner 2026-11-26: no FormatJS Intl now (revisit in 1d on concrete need).
- Task 0 review (a717071b6fa0d6867): Needs fixes — structuredClone __proto__ own key; secrets set echo; Weak*/Promise DataCloneError. Round 1 sent. Ruling: clap differences (deepest repeated global flag wins; hyphen-leading positionals refused; -h prints help) accepted — trusted terminal CLI — cost: minor CLI UX changes; walk on a file root yields nothing (harmless).
- 1c T1 review (a062f740f1834dfe3): Approved; follow-up sent (message for every AppError, doc fix, opaque border fallback, launch-app retry). Ruling: Back always enabled (Cancel idle / swallowed busy) supersedes the brief's 'enabled only while idle' — later tasks follow this rule.
- 1c T3 review (a9ee2202e2d72b1ea): Needs fixes — lost window push via lossy watch; unbounded slots/tool calls; truncatedBytes overflow panic. Round 1 sent with minors 4-6. Ruling for Task 7: approval cards/actions only from pending_approvals in the trusted frame; runtime task_id only positions a card, never its content (position not trusted either).
- 1c T3 re-review (a7648d44d4a00afb5): Approved. Ruling: carry a total held-bytes budget for the conversation holder (evict oldest entries by bytes, e.g. 64 MiB; count once, not per copy) into Task 4 notes — cheap, keeps the boundary bounded — cost: very long histories drop older entries sooner. Minors (leading-zero ids, extra Arc, ptr_eq test) accepted.
- 1c T4 review (a3f2e0656fd675485): Needs fixes — unlimited CapabilityRequired notices (per-origin); grant_from_notice mints inert grants for denied caps. Round 1 sent + minors (single-tx grant, remove_secret refuses provider key, docs). Ruling: Task 6/7 debounce Platform::approvals notifications; Settings shows usage/activity detail as untrusted plain text.
- 1c T4 re-review (afcf9d4048ce7eb22): Approved. Ruling: carry Minor 1 (notices() ordering: non-CapabilityRequired kinds first, then newest, so StorageTerminal/BudgetCap are never hidden by the 100 limit) into Task 7 notes; Minor 2 (any live deny grant blocks grant_from_notice) accepted as conservative.
- 1c T5 review (aa0889bd6150d21e1): Approved. Ruling: carry Minors 1 (install-flutter.sh version check SIGPIPE), 2 (don't write global git config; scope safe.directory to Flutter's git or document), 3 (test.sh: clear message if frb tools missing), 4 (UI shows init failure reason and resubscribes when core comes up), 5 (status debugPrint only in debug) into Task 6.
- 1c T6 re-review (aa0d6c901d06f4323): Approved; independent audit found no other frame escapes in a2ui_flutter 0.5.0. Ruling: TextField selection toolbar Share/process-text actions on agent-seeded text accepted for 1c (user must select + pick; opens OS/other-app UI, not PiDroid-looking UI) — cost: user can hand agent text to another app deliberately.
- 1c T7 review (a57478418a5e9a339): Approved. Ruling: box assistant/streaming chat Markdown in AgentContentFrame (agent text could mimic the card and prime the user) — sent as follow-up with NoticeCard double-tap guard and SelectionArea; M3 (card stays disabled if inbox stream errors) and M4 (rustfmt cosmetic) accepted.
- 1c T8 re-review (a44d7c69eeceab270): Approved; C1 closed (intent routes only inbox; export only from CreateDocument result; exact content:// match; one export per pick; restore equally protected). Ruling: carry Minor 1 (Backup.kt delete target on any exception) and Minor 3 (Rust refusal carries a distinct `provider_key` error code; drop the hard-coded "anthropic" in the UI) into Task 9; Minor 2 accepted.
- Ruling F1: one fix wave (final-fix-wave.md). All feed rows (user, assistant, tool, failure) are runtime-reported and render inside AgentContentFrame; only PiDroid chrome outside — cost: user bubbles sit inside the agent box visually.
- Ruling F2: notifications capped at the 5 oldest pending approvals + one summary notification — cost: later approvals only via Inbox/summary.
- Ruling F3: MAX_HELD_BYTES 16 MiB and a bounded snapshot to Flutter (≤200 items / 8 MiB) — cost: more "Load earlier" on long sessions.
- 1c final fix wave: c7c9dfd..e76f339 (438ed86, 0e537eb, e76f339); test.sh passed (71 Flutter), emulator ui 6/6, notify 3/3; pushed. Ruling: test.sh compares ui/android diff before/after --config-only instead of literal --exit-code (doesn't fail on the developer's own uncommitted edits) — accepted.
- Ruling: composer restore after a mid-turn failure can duplicate an already-accepted message; composer hidden on Settings loses text on failure — carry to 1d (conversation UX) — cost: rare duplicate message.
- Ruling: old agent's forward task can blank the new agent's live state after a quick re-boot until the next push — carry to 1d (guard on generation) — cost: momentary blank live bubble.
- Ruling: "N more approvals" summary re-alerts after swipe/background — carry to 1d (silent group) — cost: an extra alert.

## Carried into plan 1d
- Agent boxes need a height cap or persistent label before agent actions are forwarded.
- Composer: no duplicate after a mid-turn failure; keep text when the composer is hidden.
- Guard the live-state reset on agent generation.
- Silent re-posts for the approvals summary notification.
- Deferred scope: surface writes/Pin, tool views and inline render_ui, multiple conversations, faulted-task Retry, A2UI conformance fixtures, A2UI actions on Home.

## Later phases
- Support all valid filenames incl. RTL/ZWNJ (Cf).
- Text-selection toolbar Share/process-text on agent-seeded text (accepted residual).
- Release prep: APK size (57.6 MB with Flutter), minify/R8 keep rules, resource shrinking.

## Owner device checks
- ui/android/README.md Pixel checklist items 1–27.
