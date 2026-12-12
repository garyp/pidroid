# PiDroid v2 Phase 1c (Flutter Shell) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the 1b framework-view screen with the Flutter UI shell: Home rendered from `surfaces.db` before the agent runtime starts, the conversation view rendered from the transcript with tool rows, the trusted approval card on the approval channel, the Inbox, unlock-required notification approvals, and Settings for the provider key, grants, activity, budgets, secrets, folders and backup.

**Architecture:**

- **Kotlin keeps owning the core.** `Application.onCreate` still installs the JNI singleton (1b). `MainActivity` becomes a `FlutterFragmentActivity` (a `ComponentActivity`, so Jetpack's Activity Result API works; J2). Dart's `flutter_rust_bridge` (frb) opens the same `libpidroid_core.so` the process already loaded, so it sees the same statics and **attaches** to the `App` that JNI init registered (spec §7.1). A new Flutter engine (activity recreate; the debug deep link `pidroid-debug://recreate` forces one) attaches again; nothing is held in Dart.
- **Platform-neutral first, again.** Everything the UI shows is computed in Rust and tested on Linux: the conversation feed (merged, capped, tool calls joined to their results), the Inbox (pending approvals, notices with Rust-written text), Home surfaces, settings data. `App` exposes each as a `tokio::sync::watch` value; the frb layer (`crate::ui::api`) only pumps those values into Dart streams and forwards calls.
- **The runtime feeds the conversation view, not the trusted card.** The agent runtime (untrusted) pushes a compact shape of Durable's conversation view through a new host function `ui_conversation`. Approval cards come only from the broker's `policy.db` rows; answers go only through `crate::ui::api::approval::answer_approval` (Dart) and `Native.answerApproval` (notification actions).
- **Dart is a viewer.** Pure widgets over a `Gateway` interface; tests run against a fake gateway on Linux (`flutter test`). On the emulator, an `integration_test` build of the debug APK drives the real core against the in-app mock provider and logs results in the 1b self-test protocol.

**Tech Stack:** Flutter 3.50.1 (Dart 3.14.0), flutter_rust_bridge 2.13.0, a2ui_flutter 0.5.0 + a2ui_core 0.9.0, flutter_markdown_plus 1.0.12, intl 0.20.3; Jetpack `androidx.activity` 1.13.0, `androidx.lifecycle` (viewmodel, process) 2.11.1, `androidx.core:core-ktx` 1.19.1; Rust 1.97.0 core from 1a/1b; Kotlin 2.4.21, AGP 9.5.2, Gradle 9.9.2 (1b); runcloud CLI 0.2.232.

**Spec:** [`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md). Read §6.1–6.4, §7.1 (core ownership), §7.3 (Approvals, Approval UI, UI→Rust-core messages, Audit), §7.4 (databases, Home surfaces, export/restore), §7.6, §10, §11 Phase 1.

**Inputs:**

- [Plan 1a](2026-11-25-pidroid-v2-phase1a-core-foundation.md) and [its rulings](2026-11-26-pidroid-v2-phase1a-rulings.md): Global Constraints still bind; "Later plans" lists 1c.
- [Plan 1b](2026-11-26-pidroid-v2-phase1b-android-host.md) and [its rulings](2026-11-26-pidroid-v2-phase1b-rulings.md): Global Constraints still bind; 1b-R9 (unlock-required approvals arrive in 1c), 1b-R11 (restore stays in `RestoreActivity` in `:restore`), Q14 (`App::answer_approval` arrives in 1c), "Later phases" 1c items.
- [Spike 0.1 report](../spikes/2026-11-24-spike-0.1-js-host.md); `CLAUDE.md` (runcloud CLI, API 36 emulator, no migration code, the dependency policy).
- [Preflight scan](../../../.superpowers/sdd/2026-11-26-pidroid-v2-phase1c-flutter-shell/preflight.md) (C1–C16, S1–S6, R1–R6, M1–M13, O1–O3, J1–J4, P1–P10), the [Jetpack review](../../../.superpowers/sdd/2026-11-26-pidroid-v2-phase1c-flutter-shell/jetpack-review.md), and the controller's rulings in that directory's `progress.md`.

## Preflight rulings (2026-11-26, applied to this text)

Owner decisions recorded at the top of `progress.md` stand: the `ui/android` move, the young pins, Flutter's AndroidX, the AGP workaround-then-stop, the 1d deferrals, flutter_markdown_plus 1.0.12, subagent-driven execution, and the dependency policy now in `CLAUDE.md`.

- **J1.** Task 1 rewrites `RestoreActivity` as a `ComponentActivity` with a `ViewModel` (`androidx.activity:activity` 1.13.0, `androidx.lifecycle:lifecycle-viewmodel` 2.11.1) and an `OnBackPressedCallback`: a recreate during a check or a restore keeps the job and the busy state.
- **J2.** `MainActivity` extends `FlutterFragmentActivity`; the three pickers and the `POST_NOTIFICATIONS` request use Activity Result contracts (Tasks 5, 8, 9).
- **J3.** Export asks for the passphrase after the save picker returns; no passphrase is held across the picker, and a picker result delivered to a recreated activity still reaches the Backup page (Task 8).
- **J4.** Files a task touches that write `SharedPreferences` use core-ktx `edit(commit = true) {}`; the notification foreground flag is `ProcessLifecycleOwner` (`androidx.lifecycle:lifecycle-process` 2.11.1), Task 9.
- **P1.** Every preflight suggestion C1–C16 and R1–R4 is applied as written, in the task that owns the code (including the debug-only `recreate()` deep link for C13, the Pixel check through a restored debug-made backup for C16, and JS-side caps for R1). The minor items M1–M13 are fixed in the task text too.
- **P2.** Global Constraints follow `CLAUDE.md`'s dependency policy (G1): Jetpack freely and preferred; widely used Flutter/Dart and Rust packages over hand-rolled code; ask the owner before any other library.
- **P3.** S1: user rows render through `SafeMarkdown` too. S2: the Inbox notice grant stays (1c-R13). S3: **Remove** is the "reset surface" action while 1c has no writer (1c-R14). S4: faulted-task **Retry** in the Inbox is deferred to 1d. S5: A2UI conformance fixtures are deferred to 1d with `render_ui`. S6: the trusted frame uses the theme's `tertiary` color; trust comes from the frame and the agent-content boxing.
- **P4.** Simplifications: one throttle only (the runtime's `UI_PUSH_MS`; `UI_STREAM_MS` is gone); `FlutterFragmentActivity` with the Activity Result API; `intl` `DateFormat` for times; std `str::floor_char_boundary` for cuts. The host channel stays a hand-written `MethodChannel` (no `pigeon`).
- **P5.** J1–J4 are applied to this text.

## Scope decisions (made while writing this plan)

- **`surfaces.db` does not exist yet.** Nothing in 1a/1b writes or reads it, and its writers arrive in 1d (`pidroid:surface` with `surface:write`, and the a2ui built-in's `render_ui`, whose inline surfaces the user pins). **1c builds the store, the trusted pin/unpin API and Home**, so Home renders from stored surfaces before the runtime starts (spec §7.4, the 1 s target). In 1c only the trusted UI writes it (the integration test pins a fixture). Catalog-schema validation of writes arrives with the untrusted writer (`surface:write`, 1d); 1c checks shape and size.
- **Tool views and inline `render_ui` surfaces wait for 1d.** No extension declares a view before the loader reads `pidroid.toolViews`, and no tool emits wire messages before `render_ui`. 1c renders every tool call as the spec's fallback row (name, one-line argument summary, status, text output, raw `details` collapsed) and builds the A2UI renderer setup (catalog, agent-content frame) that 1d reuses for inline surfaces and views.
- **One conversation.** The runtime has only the root conversation until conversation-meta (1d) adds the list. The Conversation tab shows it.
- **Composer:** text only (system dictation included). Attachments, share-in and the model picker arrive with their built-ins (1d); v1 has one configured model.
- **A2UI actions** on Home surfaces are inert in 1c (the a2ui built-in in 1d defines how an action becomes a turn); renderer functions with external effects are absent (`openUrl` unset).
- **Restore stays native** in `RestoreActivity` in the `:restore` process (1b-R11, O12): no core, no frb there. 1c binds its preview to the archive digest, gives it readable errors and the trusted styling, and moves its state into a `ViewModel` (J1).
- **Deferred to 1d** (P3): the Inbox's faulted-task **Retry** (S4; until then a faulted run shows only as `runFailure` in Chat) and A2UI conformance fixtures (S5, with `render_ui`).
- **`/shared` listing.** Picked trees grant read on their own prefix only, so listing `/shared` itself still asks (tree names are user data). 1c keeps that and pins it with a test; the card shows it like any other fs request.
- **The repository layout changes:** `android/` moves to `ui/android/` (Task 5). Flutter's settings plugin loader requires the Flutter project to be the parent of the Gradle root.

## Global Constraints

Every task's requirements include this section. "(proposal)" marks a value this plan chose where the spec, the ODs and earlier rulings are silent.

### Carried (still binding)

- **Plan 1a's and 1b's Global Constraints apply unchanged**, except the 1b "runtime library dependencies: none" line, which `CLAUDE.md`'s dependency policy replaces (P2).
- **Dependencies follow `CLAUDE.md`** (owner, 2026-11-26): Android/Kotlin uses Jetpack (AndroidX) freely and prefers it to hand-rolled code; Flutter/Dart and Rust use widely used packages rather than reinventing them. Ask the owner before any other third-party library (Android: unless a de facto standard such as OkHttp). Flutter's embedding and its plugins' AndroidX dependencies are accepted (owner).
- **SharedPreferences writes** in a file a task already edits use core-ktx `prefs.edit(commit = true) { … }` (J4); no task edits a file only for this.
- **Accessibility labels:** every icon-only button (Tasks 6–8) has a `tooltip`, which is its semantics label; text buttons are labelled by their text. Task 10's fallback driver taps by these labels (M3).
- **No backwards compatibility and no migration code** (CLAUDE.md, O11). A new store starts at its version 1; any other stored version is refused with an error that says to delete the data directory.
- **Build Rust from `core/`**; the no-test-hooks build is `cargo test -p pidroid-core`, never `--workspace`.
- **No real API keys in any test.** Tests use `test-key` against loopback mocks. Real-key runs are the owner's, on the device build.
- **No adb on run.cloud.** Upload with `runcloud asset push`; drive with `runcloud android create/launch-app/open-url/logs/permissions/delete` (CLAUDE.md setup). The emulator is API 36; minSdk stays 36.
- **Keep it simple** (owner): the simpler version wherever the core goals are not compromised. No permission-system redesign (O8): grants, scopes and targets stay as 1a built them.
- **Backup/restore is rarely used** (O12): no optimization; restore only in the shut-down `:restore` process.

### Toolchain pins (checked available 2026-11-26)

| Item | Pin | Where it comes from |
|---|---|---|
| Flutter SDK | 3.50.1 stable (Dart 3.14.0), `stable/linux/flutter_linux_3.50.1-stable.tar.xz`, SHA-256 `4ad17fc8462fbcef2ba19ff4a78c0a16b7147fde1add8578e267ea62cdb92678` | `storage.googleapis.com/flutter_infra_release`, installed by `scripts/install-flutter.sh` (Task 5) |
| `flutter_rust_bridge` (Rust crate) | `=2.13.0`, `default-features = false`, features `["anyhow", "dart-opaque", "log", "portable-atomic", "rust-async", "thread-pool"]` (no `user-utils`: the core already installs its own `android_logger`) | crates.io |
| `flutter_rust_bridge_codegen` | 2.13.0, `cargo install --locked` | crates.io |
| `flutter_rust_bridge` (Dart) | 2.13.0 | pub.dev |
| `a2ui_flutter` / `a2ui_core` | 0.5.0 / 0.9.0 (spec §5: 0.5.0 supports A2UI 1.0) | pub.dev |
| `flutter_markdown_plus` | 1.0.12 | pub.dev |
| `flutter_lints` (dev) | 6.0.0 | pub.dev |
| `intl` | 0.20.3 (direct pin; already transitive through `a2ui_core`) — `DateFormat` for times (P4) | pub.dev |
| `integration_test`, `flutter_test` (dev) | from the SDK | — |
| `androidx.activity:activity` | 1.13.0 (`ComponentActivity`, `OnBackPressedCallback`, Activity Result API) | Google Maven |
| `androidx.lifecycle:lifecycle-viewmodel` | 2.11.1 (`RestoreActivity`'s `ViewModel`, J1) | Google Maven |
| `androidx.lifecycle:lifecycle-process` | 2.11.1 (`ProcessLifecycleOwner`, J4) | Google Maven |
| `androidx.core:core-ktx` | 1.19.1 (`SharedPreferences.edit`, J4; added by the first task that uses it) | Google Maven |

`FlutterFragmentActivity` brings `androidx.fragment` through Flutter's embedding; declare `androidx.fragment:fragment:1.9.1` only if Gradle reports it missing.

- **Exact pins**, no `^` or `~`, in `ui/pubspec.yaml` (`environment: sdk: ">=3.14.0 <4.0.0"`, `flutter: 3.50.1`). Commit `ui/pubspec.lock` and `core/Cargo.lock`.
- **frb codegen output is committed** (`ui/lib/src/rust/**`, `core/pidroid-core/src/frb_generated.rs`); `scripts/test.sh` regenerates it and fails on any diff.
- **No Rust enums with data and no `u64`/`usize` in the frb API** (`crate::ui::api`): frb would need `freezed` for the first and maps the second to `BigInt`. Integers are `i64`; variants are plain enums plus `Option` fields.

### Layout after Task 5

| Path | Contents |
|---|---|
| `ui/pubspec.yaml`, `ui/pubspec.lock`, `ui/analysis_options.yaml`, `ui/flutter_rust_bridge.yaml`, `ui/.gitignore` | the Flutter project |
| `ui/lib/` | Dart sources (below); `ui/lib/src/rust/` is frb output |
| `ui/test/`, `ui/integration_test/` | widget/golden tests; the emulator UI test |
| `ui/android/` | the 1b Gradle project, moved with `git mv` (history kept) |

### UI gateway values (proposal)

| Name | Value | Use |
|---|---|---|
| `UI_PUSH_MS` | 100 ms | the runtime waits this long after each `ui_conversation` push (its watch folds commits meanwhile); the only throttle (P4: frb streams send every change, and `watch` coalesces) |
| `MAX_UI_TEXT` | 256 KiB (UTF-8) per text field | longer text is cut at `str::floor_char_boundary`; `truncated_bytes` says how much. The runtime applies the same cut before it serializes (R1); Rust's cut is the authority |
| `MAX_UI_JSON` | 64 KiB per serialized `args`/`details` | larger becomes `None` with `truncated_bytes` set (also in the runtime first, R1) |
| `MAX_PUSH_ENTRIES` | 200 entries per push or page | more is refused `LimitExceeded` (Durable's window holds at most 100) |
| `MAX_HELD` | 1,000 entries held by `App` | the oldest drop; `has_earlier` turns true |
| `EARLIER_PAGE` | 50 entries | one "Load earlier" |
| `MAX_SURFACES` | 50 pinned surfaces | one more: `LimitExceeded` |
| `MAX_SURFACE_BYTES` | 256 KiB (`components` + `data`) | larger: `invalid` |
| A2UI catalog id accepted in 1c | `https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json` (`BasicCatalog.v1_0Id`) | anything else: `invalid` |

### `surfaces.db` (spec §7.4)

- Path `<data>/db/surfaces.db` (exported and restored with every `db/**.db`; 1a Task 17). The SQLite facade refuses the name like `policy.db` (`BadHandle`), so the runtime can never open it.
- Schema version 1 (`PRAGMA user_version = 1`), WAL:

  ```sql
  CREATE TABLE surfaces (
    id TEXT PRIMARY KEY,        -- "srf_" + 16 random hex digits
    position INTEGER NOT NULL,  -- Home order, ascending; a new pin goes last
    catalog_id TEXT NOT NULL,
    components TEXT NOT NULL,   -- JSON array of A2UI v1.0 components (flat, one with id "root")
    data TEXT NOT NULL,         -- JSON object: the surface's data model
    updated_ms INTEGER NOT NULL
  );
  ```
- **Readers and writers.** The running `Agent` owns the read-write connection (under the data-dir lock). `App` reads Home with a fresh read-only connection, also before any agent starts; a missing file is an empty Home.

### Trusted UI rules (spec §7.3 "Approval UI")

- **Trusted frame:** approval cards and grant actions in the Inbox use `TrustedFrame`: a 2 dp border in the theme's `colorScheme.tertiary` (S6: the color is not the trust signal; the frame's position outside every agent-content box is), a lock badge drawn over the border's top-left edge, and the title "PiDroid asks". The restore confirmation is the native `RestoreActivity` with the equivalent native frame (Task 1); Flutter's "Restore…" pre-dialog is a plain dialog (M11).
- **Agent content is boxed:** every A2UI surface renders inside `AgentContentFrame` (clipped, inset 8 dp, `outlineVariant` border). A surface cannot draw outside it, so it cannot draw over a trusted frame's edge (the basic catalog's `Icon` can draw a lock or any `svgPath`, so the badge alone proves nothing).
- **Card text is plain text**, never Markdown, selectable, and never ellipsized. For `net` requests the origin is its own first line in bold.
- **The agent's explanation** is shown in a separate block labelled "The agent says", in the body text style, below the Rust-generated description.
- **No network from the renderer** (spec §7.3): the PiDroid catalog replaces the basic `Image`, `Video` and `AudioPlayer` with placeholders for `http(s)` URLs (egress-backed media arrive in 1d); Markdown images render as a placeholder with the alt text; links are not opened (`device:intents.open` is 1d).

### Notification approvals (spec §7.3, §7.9)

- Channel `approvals`, importance high. One notification per pending approval (tag = approval id), title `"PiDroid asks: <tool>"`, text = the Rust description. Tapping opens the Inbox.
- Actions: "Allow once" (only when `onceAllowed`) and "Deny", each `setAuthenticationRequired(true)`, with explicit, immutable `PendingIntent`s to the non-exported `ApprovalReceiver`. Every other scope is chosen in the app.
- Shown only while the app process is in the background (`ProcessLifecycleOwner` below `STARTED`, J4; the debug `SelfTestActivity` counts as foreground too); cancelled when the approval leaves the pending list, and all cancelled when the agent stops.
- `POST_NOTIFICATIONS` is requested with `ActivityResultContracts.RequestPermission` from `MainActivity.onStart` while not granted (J2; Android itself stops asking after two refusals).

### Logging

| Who | Logcat tag / prefix |
|---|---|
| Rust | tag `pidroid` (unchanged; M12) |
| Kotlin | tag `Pidroid` (unchanged) |
| Dart | tag `flutter`, lines start `PidroidUi ` |
| Emulator UI test | tag `flutter`, lines start `PidroidTest ` with the 1b self-test grammar (`PASS`, `FAIL`, `SKIP`, `SELFTEST DONE passed= failed= expected=`); `emulator-selftest.sh ui` matches `flutter\s*: PidroidTest (.*)` (C15) |

## Review Focus

These five conditions are implied by the spec but untested by the tasks as first drawn. Each now has a test in the task that owns the code.

1. **The agent's text or a surface references a remote image or link** (a tracking beacon, spec §10 "surface image beacons"). Nothing is fetched and nothing opens: a placeholder shows the alt text. *Task 6: `markdown_never_fetches`, `catalog_media_never_fetch` (an `HttpOverrides` that fails the test on any request).*
2. **A look-alike or very long URL on an approval card** (`https://api.anthropic.com.evil.example/…` with a 2 KB path). The origin is its own bold line and no field is ellipsized, so the real host is always readable. *Task 7: `card_shows_full_origin_and_path` (golden plus assertions on the `SelectableText` widgets).*
3. **A tool returns megabytes** (a big file read, a chatty fetch). Rust cuts each field to `MAX_UI_TEXT`/`MAX_UI_JSON` and the row says how much was not shown; the app does not stall. *Task 3: `caps_long_fields` (unit) and `oversized_push_refused`.*
4. **The same approval is answered twice** (a double tap, or the app and a notification action). One answer wins, the tool runs once, and the second is `already_answered`, which the UI treats as done, not as an error. *Task 4: `answer_twice_runs_once`; Task 7: `card_disables_after_answer`.*
5. **A pinned surface that cannot render** (unknown component, broken JSON, a cycle). Only its tile shows "This surface can't be shown" with **Remove**; the rest of Home renders. *Task 6: `broken_surface_is_isolated`.*

---

## File structure

**`core/pidroid-core/src/`:**

| Path | Contents |
|---|---|
| `export.rs`, `jni/mod.rs` | digest-bound restore, readable messages (Task 1) |
| `surfaces.rs` | `SurfaceStore`, `SurfaceInput`, `SurfaceError`, `read_home` (Task 2) |
| `storage/mod.rs` | `surfaces.db` reserved (Task 2) |
| `agent.rs` | `Agent::surfaces`, the `ui_conversation` host fn, `Agent::ui_window`, `Agent::entries_before` (Tasks 2, 3); crate-private broker/notice/audit accessors (Task 4) |
| `ui/mod.rs`, `ui/conversation.rs` | `ConvHolder`, payload types, caps, assembly (Task 3) |
| `ui/inbox.rs` | notice texts, approval fields (Task 4) |
| `ui/app.rs` | `impl App` for everything the UI reads and does (Tasks 2–4) |
| `ui/api/{mod.rs,types.rs,approval.rs}` | frb API and DTOs (types from Task 3; functions in Task 5) |
| `frb_generated.rs` | frb output (Task 5) |
| `broker/{mod.rs,approvals.rs,capability.rs}`, `policy/mod.rs`, `waker.rs`, `app.rs` | change signals, `card_fields`, `Platform::approvals`, status watch (Task 4) |

**`runtime-js/src/`:** `ui-feed.ts` (shaping and caps, Task 3), `harness-adapter.ts` (watch and push, `entriesBefore`), `entry.ts` (re-exports, Task 3).

**`ui/lib/`:**

| Path | Contents |
|---|---|
| `main.dart` | init frb, run the app (Task 5) |
| `gateway/gateway.dart`, `gateway/rust_gateway.dart` | `Gateway` interface and its frb implementation (Task 5) |
| `host.dart` | `HostChannel` (MethodChannel `app.pidroid/host`) (Tasks 5, 8) |
| `shell.dart`, `composer.dart` | navigation and the composer (Tasks 5, 6, 7) |
| `safe_markdown.dart`, `catalog.dart`, `agent_frame.dart` | Task 6 |
| `home/home_page.dart`, `home/surface_view.dart` | Task 6 |
| `trusted/trusted_frame.dart`, `trusted/approval_card.dart`, `trusted/notice_card.dart` | Task 7 |
| `conversation/conversation_page.dart`, `conversation/tool_row.dart`, `conversation/overlay.dart` | Task 7 |
| `inbox/inbox_page.dart` | Task 7 |
| `settings/*.dart` | Task 8 |

**`ui/android/app/src/`** (`android/app/src/` until Task 5 moves it): `main/.../restore/RestoreActivity.kt` (Task 1), `main/.../MainActivity.kt` (FlutterFragmentActivity, Task 5), `main/.../HostChannel.kt`, `main/.../Backup.kt` (Task 8), `main/.../notify/{ApprovalNotifier,ApprovalReceiver}.kt` (Task 9), `debug/.../MockServer.kt`, `debug/.../SelfTest.kt` (Task 9), `debug/AndroidManifest.xml` (the `pidroid-debug://recreate` link, Task 5).

**Scripts:** `scripts/install-flutter.sh` (Task 5); `scripts/test.sh` (Task 5); `scripts/emulator-selftest.sh` (suite `ui`, Task 10); `scripts/build-android-libs.sh` (paths, Task 5).

---

### Task 1: Restore preview bound to the archive digest; readable backup errors

The 1a/1b carry-overs "bind the restore preview to the archive digest" and "human-readable restore/export errors", plus the trusted styling of the native restore screen and its rewrite as a `ComponentActivity` with a `ViewModel` (J1).

**Files:**
- Modify: `core/pidroid-core/src/export.rs`, `core/pidroid-core/src/app.rs` (`AppError::user_message`), `core/pidroid-core/src/jni/mod.rs` (`inspectArchive`, `restore`, `exportTo` JSON), `android/app/build.gradle.kts` (`androidx.activity:activity:1.13.0`, `androidx.lifecycle:lifecycle-viewmodel:2.11.1`; the Google Maven repository is already declared), `android/app/src/main/java/app/pidroid/core/Native.kt` (`restore` gains `digest`), `android/app/src/main/java/app/pidroid/restore/RestoreActivity.kt` (rewritten; plus `RestoreViewModel` in the same file), `android/app/src/debug/java/app/pidroid/debug/SelfTest.kt` (`export_inspect_restore` passes the digest), `core/pidroid-cli/src/main.rs` (its `restore` call inspects first and passes the digest).
- Test: `core/pidroid-core/tests/export.rs`, `core/pidroid-core/tests/app.rs`

**Interfaces:**
- Consumes: `inspect_archive`, `restore`, `RestoreSummary`, `ExportError` (1a Task 17); `AppError` (1b).
- Produces:

```rust
pub struct RestoreSummary { /* + */ pub digest: String }        // lowercase hex SHA-256 of the archive file
pub enum RestoreConfirm { Digest(String) }                       // replaces Confirmed: the digest the user saw
pub enum ExportError { /* + */ #[error("the archive changed after it was checked")] ArchiveChanged }
impl ExportError { pub fn user_message(&self) -> String; }
impl AppError { pub fn user_message(&self) -> String; }  // Export(e) => e.user_message(); NotRunning(_) => "PiDroid is not running. Open it and try again."; else Display (C9)
```

```kotlin
external fun restore(dataDir: String, archive: String, passphrase: String, digest: String): String
// inspectArchive/restore/exportTo JSON: failures are {"error": <Display>, "message": <user_message>}; inspect adds "digest"
class RestoreViewModel : ViewModel() {          // survives a recreate; the :restore process never inits the core
  val state: LiveData<RestoreState>            // Idle | Checking | Checked(summary, digest, passphrase) | Restoring | Failed(message) | Done
  fun inspect(archive: File, passphrase: String)
  fun restore(dataDir: File, archive: File)    // uses the Checked state's passphrase and digest
}
```

- **`user_message` copy** (exact):

  | Variant | Message |
  |---|---|
  | `Locked` | `PiDroid is still using its data. Close it and try again.` |
  | `BadPassphrase` | `The passphrase is wrong.` |
  | `Corrupt(_)` | `This file is not a PiDroid backup, or it is damaged.` |
  | `UnsafeArchive(_)` | `This backup contains entries PiDroid will not restore.` |
  | `UnsupportedFormat(n)` | `This backup was made by a different version of PiDroid (format {n}).` |
  | `Io(e)` | `The file could not be read or written ({e}).` |
  | `ArchiveChanged` | `The backup file changed after it was checked. Check it again.` |

- [ ] **Step 1: Write the failing tests** (`export.rs`):
  - `inspect_reports_digest`: `inspect_archive(a, pw).digest` equals `sha256(fs::read(a))` in hex.
  - `restore_needs_the_inspected_digest` (C7): after inspecting `a`, replace `a` with a second valid export made with the same passphrase; `restore(root, a, pw, RestoreConfirm::Digest(old))` is `Err(ArchiveChanged)`, and every file under `root` is byte-identical to before (reuse `bad_restores_change_nothing`'s snapshot helper).
  - `appended_byte_changes_nothing` (C7): with one byte appended to an inspected archive, restore with the old digest is `Err(Corrupt(_))` or `Err(ArchiveChanged)`, and `root` is byte-identical.
  - `restore_with_matching_digest`: the normal round trip with `Digest(summary.digest)` passes.
  - `user_messages`: each variant's `user_message()` equals the table text.
  - `app.rs` `app_error_user_messages` (C9): `AppError::Export(BadPassphrase).user_message()` is the table text; `AppError::NotRunning(_)` gives `PiDroid is not running. Open it and try again.`
  - Update every existing `RestoreConfirm::Confirmed` call site to pass the inspected digest.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test export`. Expected: FAIL (no `digest`).
- [ ] **Step 3: Implement it.**
  - `inspect_archive` and `restore_inner` read the archive through one hashing reader (`sha2::Sha256` over the file bytes) and drain it to EOF after the tar ends, so the digest covers every byte read.
  - `restore_inner` compares its digest with the confirmed one **after unpacking and checking, before the first directory move**; a mismatch removes the staging directory and returns `ArchiveChanged`.
  - JNI: add `"message"` to failure JSON of `exportTo` (`AppError::user_message`), `inspectArchive` and `restore` (`ExportError::user_message`); `inspectArchive` returns `digest`.
  - `RestoreActivity` (J1) becomes a `ComponentActivity`; `RestoreViewModel` runs `Native.inspectArchive`/`Native.restore` on a background thread and posts `RestoreState`, which the activity renders (buttons disabled while `Checking` or `Restoring`). A recreate re-renders the current state and starts nothing. Back is an `OnBackPressedCallback` enabled only while idle (it then does what Cancel does). The `Checked` state keeps the digest with its passphrase, and **Replace all data** passes both to `restore`; failures show `message` (not `error`). Wrap the summary and the "Replace all data" button in a framed `LinearLayout` (2 dp stroke in `?android:attr/colorAccent`, `android.R.drawable.ic_lock_lock` badge, title "PiDroid asks"). The debug auto-confirm path inspects first, then restores with that digest (only when `savedInstanceState == null`, as in 1b).
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS. Then `scripts/emulator-selftest.sh restore`. Expected: `PASS export_inspect_restore`. Also add to `android/README.md`'s owner checklist: rotate the device while "Replace all data" runs; the screen stays busy and the restore finishes.
- [ ] **Step 5: Commit.** Run `git add core android && git commit -m "feat: restore binds to the inspected archive digest; readable backup errors"`.

### Task 2: `surfaces.db` and Home data in Rust

**Files:**
- Create: `core/pidroid-core/src/surfaces.rs`, `core/pidroid-core/src/ui/mod.rs`, `core/pidroid-core/src/ui/app.rs`, `core/pidroid-core/src/ui/api/types.rs` (only `UiSurface` and `UiSurfaceInput` now), `core/pidroid-core/src/ui/api/mod.rs` (declares `types` only)
- Modify: `lib.rs`, `agent.rs` (open the store at start, `Agent::surfaces`), `storage/mod.rs` (reserved names), `datadir.rs` (layout doc), `app.rs` (`AppError::{Surface, Invalid}`; load Home in `start`)
- Test: `core/pidroid-core/tests/surfaces.rs` (`[[test]]`, `required-features = ["test-hooks"]`), `tests/storage_facade.rs`, `tests/export.rs`

**Interfaces:**
- Consumes: `App`, `AgentConfig::data_dir` (Home is read from `data_dir.join("db")` without a `DataDir`, M5).
- Produces:

```rust
// surfaces.rs
pub const SURFACES_DB: &str = "surfaces.db";
pub const SURFACES_VERSION: i64 = 1;
pub const BASIC_CATALOG_V1: &str = "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";
#[derive(Debug, thiserror::Error)] pub enum SurfaceError {
    #[error("invalid surface: {0}")] Invalid(String),
    #[error("LimitExceeded: at most {MAX_SURFACES} pinned surfaces")] Full,
    #[error("no surface {0}")] NotFound(String),
    #[error("surfaces.db has version {0}, but this build reads only version 1: delete the data directory")] Version(i64),
    #[error("sqlite: {0}")] Sql(String),
}
pub struct SurfaceInput { pub catalog_id: String, pub components_json: String, pub data_json: String }
pub struct StoredSurface { pub id: String, pub catalog_id: String, pub components_json: String, pub data_json: String, pub updated_ms: i64 }
pub struct SurfaceStore;   // the read-write connection, owned by Agent
impl SurfaceStore {
    pub fn open(db_dir: &Path) -> Result<Self, SurfaceError>;        // creates v1; refuses other versions
    pub fn pin(&self, s: &SurfaceInput, now_ms: u64) -> Result<String, SurfaceError>;
    pub fn unpin(&self, id: &str) -> Result<(), SurfaceError>;
}
pub fn read_home(db_dir: &Path) -> Result<Vec<StoredSurface>, SurfaceError>;   // read-only; missing file => []
// agent.rs
pub enum AgentError { /* + */ #[error(transparent)] Surface(#[from] SurfaceError) }   // Agent::start's open fails with it
// ui/api/types.rs
pub struct UiSurface { pub id: String, pub catalog_id: String, pub components_json: String, pub data_json: String }
pub struct UiSurfaceInput { pub catalog_id: String, pub components_json: String, pub data_json: String }
// ui/app.rs
impl App {
    pub fn watch_home(&self) -> watch::Receiver<Arc<Vec<UiSurface>>>;   // loaded by App::start before any boot
    pub async fn pin_surface(&self, s: UiSurfaceInput) -> Result<String, AppError>;   // needs a running agent
    pub async fn unpin_surface(&self, id: &str) -> Result<(), AppError>;
}
impl Agent { pub fn surfaces(&self) -> &SurfaceStore; }
```

- **Pin checks** (`SurfaceStore::pin`): `catalog_id == BASIC_CATALOG_V1`; `components_json` is a JSON array of objects, each with string `id` and string `component`, ids unique, one id `"root"`; `data_json` is a JSON object; `components_json.len() + data_json.len() <= MAX_SURFACE_BYTES`. Anything else is `Invalid` with the first reason.
- `App::pin_surface`/`unpin_surface` reload Home (`read_home`) and publish it. A failing `read_home` (version) logs and publishes an empty Home; `Agent::start` then fails with `SurfaceError::Version` through `AgentError`.

- [ ] **Step 1: Write the failing tests.**
  - `surfaces.rs`:
    - `home_before_boot`: pin two surfaces through a running `App` (`set_provider_key`, then `pin_surface` twice), `shutdown()`, create a **new** `App` on the same dir and call only `start(true)` (paused, no boot). `watch_home().borrow()` holds both, in pin order.
    - `missing_db_is_empty_home`: a fresh dir, `start(true)`: Home is `[]` and `db/surfaces.db` does not exist.
    - `pin_checks`: each is `Err(AppError::Surface(Invalid(_)))`: another catalog id; no `root`; duplicate ids; a component without `component`; data an array; 256 KiB + 1 bytes. A valid pin succeeds.
    - `fifty_surfaces_max`: the 51st pin is `Surface(Full)`.
    - `unpin_publishes`: after `unpin_surface(id)`, Home lacks it; `unpin_surface("srf_nope")` is `Surface(NotFound)`.
    - `old_version_refused` (M4): store the provider key first (`store_provider_key`), then set `user_version = 2` in `db/surfaces.db`; `start(false)` gives `Failed` whose text contains `delete the data directory`.
  - `storage_facade.rs`: `surfaces_db_reserved`: `sql_open {name:"surfaces.db"}` rejects `BadHandle`.
  - `export.rs`: `export_includes_surfaces`: after a pin, `ExportSummary.databases` contains `db/surfaces.db`, and a restore into a fresh dir brings the pin back (`read_home`).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test surfaces --test storage_facade --test export`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `read_home` opens with `SQLITE_OPEN_READ_ONLY` (no create) and checks `user_version` first; ids come from `getrandom`. Add `ui` and `surfaces` modules to `lib.rs`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: surfaces.db, the Home surface store, read before the agent starts"`.

### Task 3: The conversation feed

**Files:**
- Create: `runtime-js/src/ui-feed.ts`, `runtime-js/test/ui-feed.test.mjs`, `core/pidroid-core/src/ui/conversation.rs`
- Modify: `runtime-js/src/harness-adapter.ts` (start the watch after `root` in `boot`, stop it in `close`; export `entriesBefore`; boot option `uiWindowMin`), `runtime-js/src/entry.ts` (re-export `entriesBefore`, C6), `core/pidroid-core/src/agent.rs` (host fn `ui_conversation`, `Agent::ui_window`, `Agent::entries_before`, test-only `AgentConfig::debug_ui_window_min`), `ui/api/types.rs`, `ui/app.rs`, `tests/fixtures/host_table.txt` (adds `ui_conversation`)
- Test: `core/pidroid-core/tests/ui_conversation.rs` (`[[test]]`, test-hooks), unit tests in `ui/conversation.rs`, `tests/approvals.rs` (its host-table test `no_host_fn_answers_approvals` reads `host_table.txt`, M7)

**Interfaces:**
- Consumes: `Conversation.watch`, `Conversation.entries`, `LiveState` (`pi.live`) (Pi Durable 1.6.0); `hostCall`; `Agent::submit`.
- Produces:

```ts
// ui-feed.ts — the compact shapes the runtime pushes (also the Rust serde shapes, deny_unknown_fields)
export type FeedEntry =
  | { id: string; role: "user"; text: string }
  | { id: string; role: "assistant"; text: string; toolCalls: { id: string; name: string; args: unknown }[]; error?: string }
  | { id: string; role: "toolResult"; callId: string; name: string; text: string; details?: unknown; isError: boolean };
export type FeedSlot = { callId: string; taskId?: string; name: string; status: string; output?: string; details?: unknown };
export type FeedLive = { busy: boolean; streaming?: string; retryAt?: number; failure?: string; slots: FeedSlot[] };
export function shapeEntries(entries: readonly EntryRecord[]): FeedEntry[];   // other kinds and roles are skipped
export function shapeLive(live: LiveState | undefined): FeedLive;
// pushed: hostCall("ui_conversation", { before: string | null, entries?: FeedEntry[], live: FeedLive })
export async function entriesBefore(id: string, limit: number): Promise<{ entries: FeedEntry[]; more: boolean }>;
```

```rust
// ui/api/types.rs
pub enum UiItemKind { User, Assistant, Tool }
pub struct UiToolCall { pub call_id: String, pub name: String, pub args_json: Option<String>, pub done: bool, pub is_error: bool, pub details_json: Option<String> }
pub struct UiItem { pub key: String /* entry id; "tool:<callId>" for tools */, pub kind: UiItemKind, pub text: String /* user text, assistant Markdown, tool output */, pub error: Option<String>, pub tool: Option<UiToolCall>, pub truncated_bytes: i64 }
pub struct UiConversation { pub rev: i64, pub items: Vec<UiItem>, pub has_earlier: bool }
pub struct UiSlot { pub call_id: String, pub task_id: Option<String>, pub name: String /* C2 */, pub status: String, pub output: Option<String>, pub details_json: Option<String> }
pub struct UiLive { pub busy: bool, pub streaming: Option<String>, pub retry_at_ms: Option<i64>, pub failure: Option<String>, pub slots: Vec<UiSlot> }
// ui/conversation.rs — Rust mirrors of the ui-feed.ts shapes (serde, camelCase, deny_unknown_fields)
pub enum FeedEntry { User { id, text }, Assistant { id, text, tool_calls: Vec<FeedToolCall>, error: Option<String> }, ToolResult { id, call_id, name, text, details: Option<Value>, is_error } }  // #[serde(tag = "role")]
pub struct FeedToolCall { pub id: String, pub name: String, pub args: Value }
pub struct FeedSlot { pub call_id: String, pub task_id: Option<String>, pub name: String, pub status: String, pub output: Option<String>, pub details: Option<Value> }
pub struct FeedLive { pub busy: bool, pub streaming: Option<String>, pub retry_at: Option<f64>, pub failure: Option<String>, pub slots: Vec<FeedSlot> }
pub struct UiPush { pub before: Option<String>, pub entries: Option<Vec<FeedEntry>>, pub live: FeedLive }   // one parsed, capped ui_conversation call
pub(crate) struct ConvHolder;   // held entries (≤ MAX_HELD), has_earlier, rev
impl ConvHolder {
    pub fn merge_window(&mut self, before: Option<String>, entries: Vec<FeedEntry>) -> bool;  // true if items changed
    pub fn prepend_page(&mut self, entries: Vec<FeedEntry>, more: bool) -> bool;
    pub fn oldest(&self) -> Option<&str>;
    pub fn snapshot(&self) -> UiConversation;   // assembly: tool calls joined to results
}
pub(crate) fn live_from(feed: FeedLive) -> UiLive;   // caps applied
// agent.rs
impl Agent {
    pub fn ui_window(&self) -> watch::Receiver<Option<Arc<UiPush>>>;   // the latest push, parsed and capped
    pub async fn entries_before(&self, id: &str, limit: usize) -> Result<(Vec<FeedEntry>, bool), AgentError>;
}
// ui/app.rs
impl App {
    pub fn watch_conversation(&self) -> watch::Receiver<Arc<UiConversation>>;
    pub fn watch_live(&self) -> watch::Receiver<Arc<UiLive>>;
    pub async fn load_earlier(&self) -> Result<bool, AppError>;          // false when nothing is earlier
    pub async fn submit_text(&self, text: &str) -> Result<SubmitOutcome, AppError>;   // request id "ui_" + 16 random hex
}
```

- **Shaping (JS):** user text is the joined text blocks; assistant text is the joined text blocks (thinking blocks dropped), `toolCalls` from `toolCall` blocks, `error` = `errorMessage` when `stopReason` is `error`, `"stopped"` when `aborted`; a tool result's `text` is its joined text blocks (an image block becomes `[image]`). `shapeLive`: `busy` = `run` present; `streaming` = text of `generation.message`; `retryAt` = `generation.retry.at`; `failure` = `"<reason>: <detail>"` of `runFailure`; `slots` from `tools`, with `taskId: String(slot.taskId)` (Durable's id is a number; the broker stores `String(taskId)`, C3). **Caps in JS too (R1):** every text field is cut to `MAX_UI_TEXT` bytes and every `args`/`details` whose JSON is over `MAX_UI_JSON` is dropped, before anything is serialized; the cut bytes travel as `truncatedBytes` on the entry or slot (an extra optional field in both the TS and Rust shapes). Rust repeats the same caps as the authority.
- **Pushing (JS):** after `root` exists, `root.watch(BACKGROUND_CONTEXT)` (default window: newest 50, at most 100). Its listener sends `entries` only when the window's entry ids differ from the last push, always sends `live`, then waits `UI_PUSH_MS` (the watch folds commits meanwhile). `before` is the id of the newest **message-kind** entry before the window (R2): `null` when there is none. The whole listener body is in `try/catch` (a throw would end the watch with `listener_error`); errors of `hostCall` are ignored. `debug_ui_window_min` (test-only) passes `{min, max: 2 * min}`.
- **Parsing (Rust):** `ui_conversation` parses with `deny_unknown_fields`; more than `MAX_PUSH_ENTRIES` entries rejects `LimitExceeded: …`; every text field over `MAX_UI_TEXT` is cut at `str::floor_char_boundary` (P4), every `args`/`details` serialized over `MAX_UI_JSON` becomes `None`; the cut bytes add up in the item's `truncated_bytes`. It never touches the broker.
- **Merging (`merge_window`):** a window whose shaped entries are empty changes nothing while the holder is non-empty (R2). Empty holder: take the window; `has_earlier = before.is_some()`. Otherwise, if the window continues what is held (some window id is held, or `before` equals the newest held id), append the window entries not yet held, in order. Otherwise (a new runtime, a stall) replace the held entries with the window. Over `MAX_HELD`, drop the oldest and set `has_earlier`. `rev` grows on every change.
- **Assembly (`snapshot`):** each user and assistant entry is an item; each tool call in an assistant entry becomes a `Tool` item right after it (`args_json` from `args`), completed by the tool result entry with the same `callId` (`done`, `is_error`, `text`, `details_json`). A tool result whose call is not held becomes a `Tool` item with `args_json: None`. An assistant entry with no text and only tool calls yields only its tool items.
- **App wiring:** a task per booted agent forwards `ui_window` into the holder and publishes `watch_conversation` (when `merge_window` says changed) and `watch_live` (every push). The holder outlives agent restarts in the process.

- [ ] **Step 1: Write the failing tests.**
  - `ui-feed.test.mjs` (esbuild + `node:test`, like `tool-paths.test.mjs`): `shapes_user_assistant_tool` (one entry of each kind from hand-written `EntryRecord`s; thinking dropped; `toolCalls` carries id, name, args); `aborted_and_error_assistant` (`error` is `"stopped"` / the message); `shape_live_slots` (a `LiveState` with a running slot and a partial message gives `busy`, `streaming`, one slot with `taskId` that is a **string** (C3)); `caps_before_serializing` (R1: a 2 MiB tool-result text is cut to 256 KiB with `truncatedBytes`; a 100 KiB `details` is dropped and counted).
  - `ui/conversation.rs` unit tests: `merge_appends_only_new`; `gap_replaces_held`; `held_cap_drops_oldest` (1,001 entries: 1,000 held, `has_earlier`); `prepend_page_orders_older_first`; `tool_call_joined_to_result`; `orphan_result_has_no_args`; `empty_window_keeps_held` (R2); `caps_long_fields` (Review Focus 3: a 2 MiB tool output is cut to `MAX_UI_TEXT` with `truncated_bytes == 2 MiB − 256 KiB`; a 100 KiB `details` gives `details_json: None` and counts its bytes).
  - `ui_conversation.rs` (ScriptedServer, `tests/common`):
    - `turn_appears_in_feed`: hello fixture; `submit_text("hi")`; within 5 s `watch_conversation` holds `[User "hi", Assistant <fixture text>]` and `watch_live` ends `busy: false`.
    - `tool_row_joined`: `GrantAdmin` always-allow `fs:/files:write`; tool-write fixture then hello; the items are `User`, the `Tool` item `write` (`args_json` contains `/files/notes.md`, `done`, not `is_error`), then the answer.
    - `parked_slot_carries_task`: tool-write fixture, no grant: the turn parks; `watch_live` has one slot `write` with `status` `"waiting"` and a `task_id` equal to the pending approval's `task_id` (`App::pending_approvals`).
    - `earlier_pages_after_restart`: three turns; `shutdown()`; a new `App` with `debug_ui_window_min = Some(2)`; `start(false)` (M8); the feed holds 2 entries with `has_earlier`; `load_earlier()` until it returns false; the first item is then `User "turn 1"`.
    - `oversized_push_refused` (Review Focus 3): `debug_host_call("ui_conversation", …)` with 201 entries rejects `LimitExceeded`, and the feed is unchanged.
    - `tests/approvals.rs` `no_host_fn_answers_approvals` expects `ui_conversation` in the host table (M7).
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test`, then `npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test ui_conversation --test approvals`, then `cargo test -p pidroid-core --features test-hooks --lib ui::conversation`. Expected: FAIL.
- [ ] **Step 3: Implement it** as specified above.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: conversation feed from the runtime's view, capped and merged in Rust"`.

### Task 4: Inbox, approval answers and settings data in `App`

**Files:**
- Create: `core/pidroid-core/src/ui/inbox.rs`
- Modify:
  - `broker/mod.rs` and `broker/approvals.rs` (a change counter), `broker/capability.rs` (`card_fields`; `card_description` uses it);
  - `policy/mod.rs` (a notice change counter);
  - `waker.rs` (`Platform::approvals` with a no-op default; `RecordingPlatform::approvals`);
  - `agent.rs` (C5: crate-private accessors; the broker and policy handles stay inside the crate);
  - `app.rs` (status as a `watch`), `ui/app.rs`, `ui/api/types.rs`.
- Test: `core/pidroid-core/tests/ui_inbox.rs` (`[[test]]`, test-hooks), `tests/broker.rs` (`card_fields_*`)

**Interfaces:**
- Consumes: `Broker::{gate, answer, cancel_task, pending}`, `ApprovalChannel`, `PolicyStore::{notices, dismiss_notice, audit_tail}`, `GrantAdmin`, `ModelBudget::{status, set_limits}`, `Agent::{usage, secrets}`.
- Produces:

```rust
// agent.rs (C5)
impl Agent {
    pub(crate) fn broker_changes(&self) -> watch::Receiver<u64>;
    pub(crate) fn notice_changes(&self) -> watch::Receiver<u64>;
    pub(crate) fn audit_tail(&self, limit: usize) -> Result<Vec<AuditRecord>, PolicyError>;
    pub(crate) fn dismiss_notice(&self, id: i64) -> Result<(), PolicyError>;
}
// broker
impl Broker { pub fn subscribe(&self) -> watch::Receiver<u64>; }      // bumped when an approval is created, answered, cancelled
pub fn card_fields(req: &CapabilityRequest) -> Vec<(&'static str, String)>;   // net: origin first, then method, url; fs: path, op, mount
// policy
impl PolicyStore { pub fn subscribe_notices(&self) -> watch::Receiver<u64>; }  // bumped by add_notice*, dismiss_notice
// waker
pub trait Platform { /* + */ fn approvals(&self, pending: &[PendingApproval]) {} }
// RecordingPlatform: pub approvals: Mutex<Vec<Vec<String>>>   (ids of each call)
// ui/api/types.rs
pub struct UiField { pub name: String, pub value: String }
pub struct UiApproval { pub id: String, pub task_id: String, pub tool: String, pub capability: String, pub fields: Vec<UiField>, pub description: String, pub agent_says: Option<String>, pub created_ms: i64, pub once_allowed: bool }
pub struct UiNotice { pub id: i64, pub at_ms: i64, pub kind: String, pub title: String, pub body: String, pub capability: Option<String> }
pub struct UiInbox { pub approvals: Vec<UiApproval>, pub notices: Vec<UiNotice> }
pub enum UiScope { Once, OneHour, Always }
pub struct UiGrant { pub id: i64, pub capability: String, pub target: String, pub mode: String, pub scope: String, pub expires_ms: Option<i64> }
pub struct UiAudit { pub id: i64, pub at_ms: i64, pub kind: String, pub detail_json: String }
pub struct UiBudget { pub day: String, pub requests: i64, pub bytes: i64, pub limit_requests: Option<i64>, pub limit_bytes: Option<i64>, pub usage_json: String }
pub struct UiSecret { pub name: String, pub origins: Vec<String>, pub header: String }
// ui/inbox.rs
pub(crate) fn notice_text(n: &Notice) -> (String, String);       // (title, body)
pub(crate) fn approval_view(p: &PendingApproval) -> UiApproval;
// ui/app.rs
impl App {
    pub fn watch_status(&self) -> watch::Receiver<AppStatus>;
    pub fn watch_inbox(&self) -> watch::Receiver<Arc<UiInbox>>;
    pub async fn answer_approval(&self, id: &str, answer: ApprovalAnswer) -> Result<(), AppError>;
    pub async fn dismiss_notice(&self, id: i64) -> Result<(), AppError>;
    pub async fn grant_from_notice(&self, id: i64, scope: GrantScope) -> Result<i64, AppError>;
    pub async fn grants(&self) -> Result<Vec<UiGrant>, AppError>;
    pub async fn revoke_grant(&self, id: i64) -> Result<(), AppError>;
    pub async fn activity(&self, limit: usize) -> Result<Vec<UiAudit>, AppError>;   // newest first
    pub async fn budget(&self) -> Result<UiBudget, AppError>;
    pub async fn set_budget_limits(&self, requests: Option<u64>, bytes: Option<u64>) -> Result<(), AppError>;
    pub async fn secrets(&self) -> Result<Vec<UiSecret>, AppError>;
    pub async fn remove_secret(&self, name: &str) -> Result<(), AppError>;
}
```

- **Inbox wiring:** a task per booted agent recomputes the inbox on every change of `Broker::subscribe` or `PolicyStore::subscribe_notices`, publishes `watch_inbox` and calls `Platform::approvals(&pending)`. Leaving `Running` (pause, shutdown, failure) publishes an empty inbox and calls `approvals(&[])`.
- **`grant_from_notice`:** only a `CapabilityRequired` notice; the capability is parsed from the stored notice (never from the caller); mints `GrantSpec { capability, target: Any, mode: Allow, scope }`, then dismisses the notice. `Once` is `AppError::Invalid("a notice grant lasts 1 hour or always")`.
- **Notice copy** (`notice_text`, exact):

  | Kind | Title | Body |
  |---|---|---|
  | `CapabilityRequired` | `Permission needed` | `Something PiDroid ran in the background needed "{capability}". Allow it here, or dismiss.` |
  | `BudgetWarning` | `Model use at 80% of today's limit` | `Model {metric} use passed 80% of today's limit ({cap}).` from the stored `{metric, cap}` detail (C8; the gateway's detail is not widened) |
  | `BudgetCap` | `Today's model limit is reached` | `Model requests are refused until midnight. Raise the limit in Settings → Budgets.` |
  | `StorageTerminal` | `Storage failed` | `PiDroid stopped after storage failed 3 times. Export a backup in Settings → Backup, then restart the app.` |

- [ ] **Step 1: Write the failing tests.**
  - `broker.rs`: `card_fields_net_origin_first` (`net` with method and URL gives `[("origin",…),("method",…),("url",…)]`); `card_fields_fs` (`[("path",…),("op","write"),("mount","/files")]`).
  - `ui_inbox.rs`:
    - `inbox_shows_pending_then_clears`: tool-write fixture parks; `watch_inbox` has one approval, tool `write`, capability `fs:/files:write`, fields starting with `path` = `/files/notes.md`, `once_allowed`. `answer_approval(id, Allow(Once))`; then the inbox is empty, `/files/notes.md` exists, and the turn answers.
    - `answer_twice_runs_once` (Review Focus 4): two `answer_approval` calls joined concurrently: one `Ok`, the other `Err(AppError::Broker(BrokerError::AlreadyAnswered(_)))`; `debugToolResults` has exactly one `write` result.
    - `platform_gets_approvals`: `RecordingPlatform.approvals` ends `[[id]]` after the park, `[]` after the answer, and `[]` after a new park followed by `shutdown()`.
    - `notice_grant`: provoke a `CapabilityRequired` notice (`debug_host_call("vfs_write", …)` on `/files/x` without a lease); the inbox notice has title `Permission needed` and `capability` `fs:/files:write`. `grant_from_notice(id, OneHour)` mints a grant with `Target::Any` and an expiry about 1 h ahead; the notice is gone. `grant_from_notice(_, Once)` is `Invalid`; a `BudgetWarning` notice id is `Invalid`.
    - `budget_warning_text` (C8, unit in `ui/inbox.rs`): a notice with detail `{"metric":"requests","cap":1000,"day":"2026-11-26"}` gives the body `Model requests use passed 80% of today's limit (1000).`
    - `settings_roundtrip`: `grants()` lists a grant made with `App::grant`; `revoke_grant` removes it; `set_budget_limits(Some(5), None)` then `budget()` gives `limit_requests == Some(5)`, `limit_bytes == None`; `secrets()` lists `anthropic` with origin `https://api.anthropic.com` and header `x-api-key`, never a value; `activity(50)` holds `ApprovalAnswered` newest first after an answer.
    - `shared_listing_asks`: with `AgentConfig::shared = Some(DirSharedFs)` holding tree `t` and `add_shared_tree("t")` done, `tests/common::gate` (through `App::with_agent`) for task `t1` with the request `{kind:"fs", mount:"/shared", op:"read", path:"/shared"}` answers `ask`, and `watch_inbox` shows that approval with `path` `/shared` (picked trees grant only their prefix).
    - `status_watch_follows`: `watch_status` goes `MissingKey` → `Running` across `set_provider_key`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test ui_inbox --test broker`. Expected: FAIL.
- [ ] **Step 3: Implement it.** The status `watch` replaces the `status` mutex (keep `App::status()`); `kick` stays as is.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: inbox, approval answers and settings data on App, with change signals"`.

### Task 5: Flutter toolchain, the `ui/` project and the frb bridge

**Files:**
- Move: `git mv android ui/android` (then fix `.gitignore` entries `android/…` → `ui/android/…`, `ui/android/app/build.gradle.kts` `repoRoot` → `rootProject.projectDir.resolve("../..")`, every `android/` path in `scripts/*.sh`, and `ui/android/README.md` links).
- Create:
  - `scripts/install-flutter.sh`;
  - `ui/pubspec.yaml`, `ui/analysis_options.yaml` (`package:flutter_lints/flutter.yaml`, excluding `lib/src/rust/**`), `ui/flutter_rust_bridge.yaml`, `ui/.gitignore` (Flutter's usual: `.dart_tool/`, `build/`, `.flutter-plugins-dependencies`, `android/local.properties`, `android/app/src/main/java/io/flutter/plugins/`);
  - `ui/lib/main.dart`, `ui/lib/gateway/gateway.dart`, `ui/lib/gateway/rust_gateway.dart`, `ui/lib/host.dart`, `ui/lib/shell.dart` (status only for now);
  - `ui/test/fake_gateway.dart`, `ui/test/shell_test.dart`;
  - `core/pidroid-core/src/ui/api/mod.rs` (functions), `core/pidroid-core/src/ui/api/approval.rs`;
  - generated: `ui/lib/src/rust/**`, `core/pidroid-core/src/frb_generated.rs`.
- Modify: `core/Cargo.toml`, `core/pidroid-core/Cargo.toml` (`flutter_rust_bridge`), `lib.rs` (`mod frb_generated;`), `jni/mod.rs` (`init` registers the `App` with `ui::attach`), `ui/android/settings.gradle.kts`, `ui/android/app/build.gradle.kts`, `AndroidManifest.xml` (MainActivity theme and `configChanges`), `MainActivity.kt`, `ui/android/app/src/debug/AndroidManifest.xml` and `ui/android/app/src/{debug,release}/java/app/pidroid/DebugHooks.kt` (the `pidroid-debug://recreate` link, C13), `scripts/test.sh`, `scripts/emulator-selftest.sh` (paths; `flutter pub get` first, C10).

**Interfaces:**
- Consumes: every `App` method and DTO of Tasks 2–4.
- Produces (Rust, `crate::ui::api`; frb's `rust_input: crate::ui::api`):

```rust
pub struct UiStatus { pub status: String, pub error: Option<String>, pub boot_ms: Option<f64>, pub service: bool, pub alarm_at_ms: Option<i64> }
pub enum UiSubmit { Answered, Parked }
pub struct UiError { pub code: String /* not_running|already_answered|invalid|limit|failed */, pub message: String }
pub fn ui_status() -> Result<UiStatus, UiError>;                  // #[frb(sync)]; Err("not_running", "PiDroid's core is not initialized") with no App
pub fn watch_status(sink: StreamSink<UiStatus>) -> Result<(), UiError>;
pub fn watch_conversation(sink: StreamSink<UiConversation>) -> Result<(), UiError>;
pub fn watch_live(sink: StreamSink<UiLive>) -> Result<(), UiError>;
pub fn watch_inbox(sink: StreamSink<UiInbox>) -> Result<(), UiError>;
pub fn watch_home(sink: StreamSink<Vec<UiSurface>>) -> Result<(), UiError>;
pub async fn load_earlier() -> Result<bool, UiError>;
pub async fn submit(text: String) -> Result<UiSubmit, UiError>;
pub async fn set_provider_key(key: String) -> Result<UiStatus, UiError>;
pub async fn pin_surface(input: UiSurfaceInput) -> Result<String, UiError>;
pub async fn unpin_surface(id: String) -> Result<(), UiError>;
pub async fn dismiss_notice(id: i64) -> Result<(), UiError>;
pub async fn grant_from_notice(id: i64, scope: UiScope) -> Result<(), UiError>;
pub async fn grants() -> Result<Vec<UiGrant>, UiError>;
pub async fn revoke_grant(id: i64) -> Result<(), UiError>;
pub async fn activity(limit: i32) -> Result<Vec<UiAudit>, UiError>;
pub async fn budget() -> Result<UiBudget, UiError>;
pub async fn set_budget_limits(requests: Option<i64>, bytes: Option<i64>) -> Result<(), UiError>;
pub async fn secrets() -> Result<Vec<UiSecret>, UiError>;
pub async fn remove_secret(name: String) -> Result<(), UiError>;
// approval.rs — the trusted approval channel's only entry from the UI
pub async fn answer_approval(id: String, allow: bool, scope: UiScope) -> Result<(), UiError>;
// not exported to Dart (#[frb(ignore)]):
pub fn attach(app: Arc<App>, rt: tokio::runtime::Handle);        // jni init calls it once, with the core runtime's handle (R3)
pub(crate) async fn pump<T: Clone>(rx: watch::Receiver<T>, send: impl FnMut(T) -> bool);   // no throttle of its own (P4)
```

- Every async function runs its body on the core runtime (the handle `attach` stored, R3; not `App::rt`, which `App::start` sets later) and awaits the join handle, so frb's executor never runs core code. Each `watch_*` spawns `pump` there: send the current value, then each change (`watch` coalesces; the runtime's `UI_PUSH_MS` is the only throttle), until `send` fails (the Dart stream was closed, or its engine is gone). A pump whose Dart side went away notices at its next send (R6, accepted).
- `set_budget_limits` with a negative value is `invalid`; `activity` clamps `limit` to 1..=1,000.
- `AppError` → `UiError`: `NotRunning` → `not_running` ("PiDroid is not running ({status})"); `Broker(AlreadyAnswered)` → `already_answered`; `Invalid`, `Surface(Invalid|NotFound)` → `invalid`; `Surface(Full)` → `limit` (C1; runtime `LimitExceeded` errors never reach the UI); everything else → `failed` with its `Display`.

- **Dart (`ui/lib`):**

```dart
abstract interface class Gateway {           // gateway.dart; DTOs are the frb classes
  UiStatus? statusNow();
  Stream<UiStatus> status();
  Stream<UiConversation> conversation();
  Stream<UiLive> live();
  Stream<UiInbox> inbox();
  Stream<List<UiSurface>> home();
  Future<bool> loadEarlier();
  Future<UiSubmit> submit(String text);
  Future<UiStatus> setProviderKey(String key);
  Future<String> pinSurface(UiSurfaceInput input);
  Future<void> unpinSurface(String id);
  Future<void> answerApproval(String id, {required bool allow, required UiScope scope});
  Future<void> dismissNotice(int id);
  Future<void> grantFromNotice(int id, UiScope scope);
  Future<List<UiGrant>> grants();
  Future<void> revokeGrant(int id);
  Future<List<UiAudit>> activity({int limit = 200});
  Future<UiBudget> budget();
  Future<void> setBudgetLimits({int? requests, int? bytes});
  Future<List<UiSecret>> secrets();
  Future<void> removeSecret(String name);
}
class RustGateway implements Gateway { … }   // rust_gateway.dart: one line per method onto the frb functions
abstract interface class Host {             // host.dart, MethodChannel "app.pidroid/host"; methods filled in Task 8
  Future<String?> takeRoute();              // "inbox" when opened from a notification
  Stream<String> routes();                  // later routes (onNewIntent)
}
```

- `main()`: `WidgetsFlutterBinding.ensureInitialized(); await RustLib.init(); runApp(PidroidApp(gateway: RustGateway(), host: ChannelHost()));`. `RustLib.init()` opens `libpidroid_core.so`, which the process already loaded, so it attaches to the JNI-installed `App`.
- `PidroidApp` (shell.dart) is a `MaterialApp` (Material 3, light and dark from the system) whose home shows the status line `PiDroid: <status>` (and `error`) from `gateway.status()`, and logs `PidroidUi status=<s>` on each change.

- **Gradle (Flutter 3.50.1 conventions):**
  - `ui/android/settings.gradle.kts`: `pluginManagement { includeBuild("$flutterSdk/packages/flutter_tools/gradle") }` with `flutterSdk` from `FLUTTER_ROOT`, else `local.properties` `flutter.sdk` (fail with "run scripts/install-flutter.sh" otherwise); `plugins { id("dev.flutter.flutter-plugin-loader") version "1.0.0" }`. `dependencyResolutionManagement` switches to `RepositoriesMode.PREFER_SETTINGS` and adds `maven("https://storage.googleapis.com/download.flutter.io")` next to `google()` and `mavenCentral()` (C14: the Flutter plugin adds that repository per project, which `FAIL_ON_PROJECT_REPOS` refuses). This is an expected step, not an owner stop.
  - `app/build.gradle.kts`: add `id("dev.flutter.flutter-gradle-plugin")` after `com.android.application`, and `flutter { source = "../.." }`. Keep 1b's `compileSdk`, `minSdk 36`, `targetSdk 37`, NDK, ABIs and Rust tasks.
  - **If the Flutter Gradle plugin or a plugin module fails on AGP 9.5.2**: first add `android.newDsl=false` and `android.builtInKotlin=false` to `gradle.properties` (AGP 9's opt-outs) and re-apply the Kotlin plugin where AGP asks; if it still fails, stop and report to the owner (no AGP downgrade without them).
- **`MainActivity`** extends `io.flutter.embedding.android.FlutterFragmentActivity` (J2, P4: a `ComponentActivity`, so Tasks 8 and 9 register Activity Result launchers in `onCreate`). It keeps `FLAG_SECURE` (the key field moves into Flutter; superseded 2026-12-03: the owner removed `FLAG_SECURE` from every screen, screenshots are allowed), calls `Native.appOpened()` in `onResume`, and registers the `app.pidroid/host` channel in `configureFlutterEngine` (Task 5 handles `takeRoute` only). Debug build only (C13): `DebugHooks.isRecreateLink(intent)` is true for `pidroid-debug://recreate` (debug manifest: a `VIEW`/`BROWSABLE` filter on `MainActivity`, which merges into the main manifest; `singleTop`), and `MainActivity` then calls `recreate()` from `onCreate`/`onNewIntent`; the release `DebugHooks` returns false. Manifest: theme `@android:style/Theme.Material.NoActionBar`, `windowSoftInputMode="adjustResize"`, and Flutter's `configChanges` list (`orientation|keyboardHidden|keyboard|screenSize|smallestScreenSize|locale|layoutDirection|fontScale|screenLayout|density|uiMode`). The 1b views, test turn and buttons go; Tasks 8 and 9 bring their functions back in Flutter.
- **`scripts/install-flutter.sh`:** download the pinned archive into `${PIDROID_FLUTTER_DIR:-$HOME/.cache/pidroid-flutter}/3.50.1/`, check its SHA-256, extract, run `flutter config --no-analytics --android-sdk "$ANDROID_HOME"`, check `flutter --version` reports `3.50.1`, run `flutter precache --android`, run `cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked` unless that version is installed, write `ui/android/local.properties` (`flutter.sdk`, `sdk.dir`), and print the `FLUTTER_ROOT`/`PATH` exports.
- **`scripts/test.sh`:** when `flutter` is on `PATH`: `cd ui && flutter pub get`, `dart format --output=none --set-exit-if-changed` over every Dart file outside `lib/src/rust`, `flutter analyze && flutter test`, then the frb stale check (R4): hash every file under `ui/lib/src/rust` and `core/pidroid-core/src/frb_generated.rs` (`sha256sum`, sorted), run `flutter_rust_bridge_codegen generate`, hash again, and fail if the hashes differ (unlike `git diff`, this does not depend on what is staged); otherwise print `SKIPPED: Flutter (run scripts/install-flutter.sh)`. The Android block also needs Flutter now: it runs `(cd ui && flutter pub get)` first (C10; the plugin loader reads `.flutter-plugins-dependencies`), fails with `run scripts/install-flutter.sh` when `flutter` is missing, and passes `-Ptarget-platform=android-x64`. `scripts/emulator-selftest.sh` runs the same `flutter pub get` before Gradle.

- [ ] **Step 1: Install the toolchain.** Write and run `scripts/install-flutter.sh`. Expected: `Flutter 3.50.1 … Dart 3.14.0`, and `flutter_rust_bridge_codegen --version` prints `2.13.0`.
- [ ] **Step 2: Write the failing tests.**
  - `ui/test/shell_test.dart` with `FakeGateway` (a class implementing `Gateway` over `StreamController`s and recorded calls; every later Dart test uses it): `shows_status_and_error` (status `failed` with error `boom` shows both strings); `follows_status_stream` (a second status value replaces the first).
  - Rust unit test in `ui/api/mod.rs`: `pump_sends_current_then_changes_and_stops` (a `watch` channel, `send` collecting into a `Vec` and returning false after 3 values: the pump ends; the first value is the current one; no timing assertions).
  - `ui_api_errors` (unit): the `AppError` → `UiError` mapping table above, one assertion per row.
- [ ] **Step 3: Run them and confirm they fail.** Run `cd ui && flutter test` and `cd core && cargo test -p pidroid-core --lib ui::api`. Expected: FAIL.
- [ ] **Step 4: Implement it:** the move, `pubspec.yaml`, the Rust API, `flutter_rust_bridge_codegen generate` (commit its output), Dart files, Gradle, `MainActivity`, scripts.
- [ ] **Step 5: Verify on Linux.** Run `scripts/test.sh` with `FLUTTER_ROOT` and `PATH` set and `ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`. Expected: PASS, including both APKs and the release library check.
- [ ] **Step 6: Verify on the emulator.** Push the debug APK (`ui/android/app/build/outputs/apk/debug/app-debug.apk`), `runcloud android create --install-asset <id>`, `launch-app <id> app.pidroid.debug`, `logs <id> --tail 300`; then `rotate <id> landscape_left` (C11; a no-crash check only: `configChanges` keeps the activity); then `runcloud android open-url --id <id> pidroid-debug://recreate` (C13: a new engine; Back would only move the task back under predictive back); `logs` again; `delete <id>`. Expected: `pidroid: core status=missing_key` (Rust tag, M12) and `flutter: PidroidUi status=missing_key`; no crash after the rotation; after the recreate link a second `PidroidUi status=missing_key` (a new engine attached) while `core init` appears only once.
- [ ] **Step 7: Commit.** Run `git add -A ui scripts core .gitignore && git commit -m "feat: Flutter shell project, frb bridge attached to the JNI-owned core"`.

### Task 6: Shell, safe Markdown, the PiDroid catalog and Home

**Files:**
- Create: `ui/lib/safe_markdown.dart`, `ui/lib/catalog.dart`, `ui/lib/agent_frame.dart`, `ui/lib/home/home_page.dart`, `ui/lib/home/surface_view.dart`, `ui/lib/composer.dart`
- Modify: `ui/lib/shell.dart`, `ui/pubspec.yaml` (assets: none; dependencies already pinned)
- Test: `ui/test/safe_markdown_test.dart`, `ui/test/catalog_test.dart`, `ui/test/home_test.dart`, `ui/test/fixtures/surfaces/{hello.json,list.json,broken.json,fake_approval.json,beacon.json}`, `ui/test/goldens/home_hello.png`

**Interfaces:**
- Consumes: `Gateway.home()`, `Gateway.submit`, `Gateway.unpinSurface`, `UiSurface` (Task 5).
- Produces:

```dart
class SafeMarkdown extends StatelessWidget { const SafeMarkdown(this.data, {super.key, this.selectable = true}); }
CatalogImplementation pidroidCatalog();   // basic catalog: Image/Video/AudioPlayer replaced, openUrl unset
class AgentContentFrame extends StatelessWidget { const AgentContentFrame({super.key, required this.child}); }
class SurfaceView extends StatefulWidget {          // one surface from stored structure + data
  const SurfaceView({super.key, required this.surface, this.onRemove});
}
List<Map<String, Object?>> surfaceMessages(UiSurface s);   // createSurface, updateComponents, updateDataModel(path "/")
class PidroidShell extends StatefulWidget { const PidroidShell({super.key, required this.gateway, required this.host}); }
class Composer extends StatefulWidget { const Composer({super.key, required this.onSend}); }  // onSend: Future<void> Function(String)
```

- **Shell:** `NavigationBar` with Home, Inbox, Chat, Settings (Inbox shows a badge with the approval count; its page is Task 7; Settings is Task 8; until then each is a placeholder `Text`). The composer sits under Home, Inbox and Chat (not Settings, whose pages are forms; M13, accepted); sending calls `gateway.submit` and switches to Chat. While status is not `running`, Chat shows `Starting…` (or the error) instead of the conversation (spec §7.6: conversations after the runtime starts).
- **SafeMarkdown:** `flutter_markdown_plus` `MarkdownBody` with `imageBuilder` → a grey box with the alt text and a broken-image icon, and `onTapLink` → `null`-op (links render styled, inert); `selectable`.
- **pidroidCatalog:** a copy of `basicCatalog()` (M9: its `id`, `functions`, `schemaId`, `title`, `description`, `protocolVersion`, `instructions`, `definitions`, and each component's `allowedParents`/`allowedChildren`) whose `Image`, `Video` and `AudioPlayer` are replaced by `ComponentImplementation`s with the basic definition's `name`, `schema`, `allowedParents` and `allowedChildren` and builders that show a placeholder labelled with the component's `description`/alt property (or the name) for any `http(s)` URL; the catalog `id` stays `BasicCatalog.v1_0Id`. The surface is wrapped in `A2uiMarkdown(builder: (ctx, md, style) => SafeMarkdown(md))`.
- **SurfaceView:** owns one `MessageProcessor(catalogs: [pidroidCatalog()])`; feeds `surfaceMessages`; renders `AgentContentFrame(child: A2uiSurface(surface))`. Any `A2uiError` from `processMessages`, an `onError` event, or a build error caught by an `ErrorWidget.builder` scope for that subtree shows instead: `This surface can't be shown.` and a **Remove** button calling `onRemove`. Actions are not forwarded (1d).
- **Home:** a list of `SurfaceView`s from `gateway.home()`; empty: `Nothing pinned yet. Surfaces you pin from a conversation show up here.`; each tile's overflow menu has **Remove from Home** (`unpinSurface`).

- [ ] **Step 1: Write the failing tests.**
  - `safe_markdown_test.dart`: `markdown_never_fetches` (Review Focus 1): under `HttpOverrides.runZoned` with a client whose every method throws `TestFailure`, pump `SafeMarkdown('![beacon](https://evil.example/p.gif) [x](https://evil.example)')`; `find.text('beacon')` finds the placeholder, no `Image` widget exists, and tapping the link does nothing.
  - `catalog_test.dart`: `catalog_media_never_fetch` (Review Focus 1): `beacon.json` (an `Image`, a `Video` and an `AudioPlayer` with `https://evil.example/…` URLs) renders three placeholders under the same throwing `HttpOverrides`; `catalog_keeps_basic_components` (every name in `BasicComponents.all` is in `pidroidCatalog().components`).
  - `home_test.dart`:
    - `empty_home_text`.
    - `renders_pinned_in_order`: `hello.json` and `list.json` appear in order; golden `goldens/home_hello.png` for `hello.json` alone.
    - `broken_surface_is_isolated` (Review Focus 5): `broken.json` (an unknown component and a child id that does not exist) between two good surfaces: one tile says `This surface can't be shown.`, its **Remove** calls `unpinSurface` with its id, and both good surfaces render.
    - `surface_cannot_pose_as_trusted`: `fake_approval.json` (a `Card` with a `lock` icon, "PiDroid asks", Allow/Deny buttons) renders inside an `AgentContentFrame`; there is no `TrustedFrame` ancestor (Task 7 type; until then assert the `AgentContentFrame` ancestor only, and add the `TrustedFrame` assertion in Task 7); tapping its "Allow" never calls `answerApproval`.
    - `composer_submits_and_switches`: typing `hello` and tapping send calls `gateway.submit('hello')` and selects Chat.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Generate the golden with `flutter test --update-goldens test/home_test.dart` once the widget is right, and commit it.
- [ ] **Step 4: Verify.** Run `cd ui && flutter test && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add ui && git commit -m "feat: shell, safe Markdown, network-free catalog and Home from stored surfaces"`.

### Task 7: Conversation view, tool rows, the trusted approval card and the Inbox

**Files:**
- Create: `ui/lib/trusted/trusted_frame.dart`, `ui/lib/trusted/approval_card.dart`, `ui/lib/trusted/notice_card.dart`, `ui/lib/conversation/conversation_page.dart`, `ui/lib/conversation/tool_row.dart`, `ui/lib/conversation/overlay.dart`, `ui/lib/inbox/inbox_page.dart`
- Modify: `ui/lib/shell.dart` (Chat and Inbox tabs), `ui/test/home_test.dart` (the `TrustedFrame` assertion)
- Test: `ui/test/overlay_test.dart`, `ui/test/approval_card_test.dart`, `ui/test/conversation_test.dart`, `ui/test/inbox_test.dart`, `ui/test/goldens/{approval_card_fs.png,approval_card_net_long.png}`

**Interfaces:**
- Consumes: `Gateway.{conversation, live, inbox, loadEarlier, answerApproval, dismissNotice, grantFromNotice}`; `SafeMarkdown` (Task 6).
- Produces:

```dart
class TrustedFrame extends StatelessWidget { const TrustedFrame({super.key, required this.child}); }
class ApprovalCard extends StatefulWidget {
  const ApprovalCard({super.key, required this.approval, required this.onAnswer});
  // onAnswer: Future<void> Function(bool allow, UiScope scope)
}
class NoticeCard extends StatelessWidget { const NoticeCard({super.key, required this.notice, required this.gateway}); }
/// One rendered row: a conversation item with its live slot and pending approval, if any.
class ChatRow { final UiItem? item; final UiSlot? slot; final UiApproval? approval; final String? streaming; }
List<ChatRow> overlay(UiConversation conv, UiLive live, List<UiApproval> approvals);
String argsSummary(String? argsJson);   // one line, ≤ 120 chars: `key: value` pairs of the top-level object
```

- **`overlay` rules:** each item becomes a row; a `Tool` item takes the live slot with the same `callId` (its `status`, running `output`, `details_json` replace the item's while the item is not `done`); a slot whose call is not among the items yet becomes a tool row of its own, titled with the slot's `name` (C2); a pending approval whose `task_id` equals a row's slot `task_id` attaches to that row; `live.streaming`, when present, is a trailing assistant row. Approvals attached nowhere are not shown in Chat (the Inbox shows every approval).
- **Conversation page:** a reversed `ListView` of rows. User rows: a bubble rendered with `SafeMarkdown` (S1: spec §7.6 renders user and assistant messages as Markdown, through the same safe renderer). Assistant rows: `SafeMarkdown`, with `error` shown below in the error color. Tool rows (`ToolRow`): an icon by status (`pending`, `running`, `sleeping`, `waiting`, done, error), the tool name, `argsSummary`, and, collapsed by default, the output text (monospace, selectable) and the raw `details_json` under "Details"; `truncated_bytes > 0` adds `<n> bytes not shown`. An attached approval renders as an `ApprovalCard` under its row. `live.retry_at_ms` shows `Retrying at <time>` (`intl` `DateFormat.Hms()`, P4); `live.failure` shows `Last run failed: <failure>`. A top row **Load earlier** while `has_earlier` (calls `loadEarlier`).
- **ApprovalCard** (inside `TrustedFrame`): title `PiDroid asks`; `Tool: <tool>`; then `capability` in monospace; then each field as `<name>` label over its value (plain, selectable, `softWrap`, no `maxLines`, no ellipsis); for a `net` request the `origin` field is the first line, bold. Then `description`. Then, if present, the block `The agent says` with `agent_says`. A `SegmentedButton<UiScope>` (`Once` shown only when `once_allowed`; default `Once`, else `OneHour`; labels `Once`, `1 hour`, `Always`) and two buttons **Allow** and **Deny**. After a tap both buttons are disabled until the call returns; `UiError.code == "already_answered"` counts as success; any other error re-enables them and shows its `message`.
- **Inbox page:** every pending approval as an `ApprovalCard`, newest first; then notices as `NoticeCard`s with **Dismiss**, and for `CapabilityRequired` also **Allow for 1 hour** and **Always allow** (inside `TrustedFrame`, calling `grantFromNotice`); empty: `Nothing needs you.`

- [ ] **Step 1: Write the failing tests.**
  - `overlay_test.dart`: `slot_updates_running_tool`; `slot_without_item_is_a_row`; `approval_attaches_by_task_id`; `streaming_is_trailing_row`; `done_item_ignores_stale_slot`.
  - `approval_card_test.dart`:
    - `card_fields_and_agent_says`: an fs approval shows `/files/notes.md`, the description, `The agent says` and its text; goldens `approval_card_fs.png`.
    - `card_shows_full_origin_and_path` (Review Focus 2): a `net` approval with origin `https://api.anthropic.com.evil.example` and a URL of 2,000 characters: the origin is the first field and bold, every field is a `SelectableText` (M10: find them with `find.byType(SelectableText)`, and assert there are as many as fields) with `maxLines == null`, no `Text` inside the card has `overflow == TextOverflow.ellipsis`, and the whole URL string is found; golden `approval_card_net_long.png`.
    - `once_hidden_when_not_allowed`: `once_allowed: false` has no `Once` segment and defaults to `1 hour`.
    - `card_disables_after_answer` (Review Focus 4): tapping **Allow** twice quickly calls `onAnswer` once with `(true, UiScope.once)`; an `already_answered` error is not shown; an `invalid` error shows its message and re-enables the buttons.
  - `conversation_test.dart`: `renders_items_and_tool_row` (user text `**hi**` renders bold through `SafeMarkdown` (S1), assistant Markdown, a done `write` row with `path: /files/notes.md` summary; expanding shows the output); `inline_card_under_waiting_tool` (a waiting slot with an approval shows an `ApprovalCard` under the row and **Allow** calls `gateway.answerApproval(id, allow: true, scope: UiScope.once)`); `truncation_note`; `load_earlier_button`; `starting_placeholder` (status `starting` shows `Starting…`).
  - `inbox_test.dart`: `lists_approvals_and_notices`; `notice_grant_buttons` (**Always allow** calls `grantFromNotice(id, UiScope.always)`; a `BudgetCap` notice has only **Dismiss**); `empty_inbox_text`.
  - `home_test.dart`: extend `surface_cannot_pose_as_trusted` with "no `TrustedFrame` ancestor".
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Generate the two goldens with `--update-goldens` once the card is right, and commit them.
- [ ] **Step 4: Verify.** Run `cd ui && flutter test && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add ui && git commit -m "feat: conversation view with tool rows, the trusted approval card and the Inbox"`.

### Task 8: Settings and the host channel

**Files:**
- Create: `ui/lib/settings/{settings_page,key_page,grants_page,activity_page,budget_page,secrets_page,folders_page,backup_page,diagnostics_page}.dart`, `ui/android/app/src/main/java/app/pidroid/HostChannel.kt`, `ui/android/app/src/main/java/app/pidroid/Backup.kt`
- Modify: `ui/lib/host.dart`, `ui/lib/shell.dart` (route `export` opens Backup), `ui/lib/home/home_page.dart` (the cold-start log, M2), `MainActivity.kt` (registers the Activity Result launchers in `onCreate` and hands them to `HostChannel`, J2)
- Test: `ui/test/settings_test.dart`, `ui/test/fake_host.dart`

**Interfaces:**
- Consumes: the `Gateway` settings methods (Task 5); `Native.{addSharedTree, forgetSharedTree, exportTo}`, `SafTrees`, `Restore.begin` (1b).
- Produces:

```dart
abstract interface class Host {          // host.dart, adds to Task 5's two methods
  Future<List<String>> folders();                         // SafTrees names
  Future<String> pickFolder();                            // picked tree name; throws HostError(message)
  Future<void> forgetFolder(String name);
  Future<String?> pickExportTarget();                     // the save picker first (J3): a document URI, or null when cancelled
  Future<String> exportTo(String uri, String passphrase); // "Saved: <n> files, <bytes>"; throws HostError(message)
  Future<void> restoreBackup();                           // picks a file, then hands over to RestoreActivity (process exits)
  Future<int?> processUptimeMs();                         // ms since this process started
}
class HostError implements Exception { final String message; }
```

```kotlin
class HostChannel(private val activity: Activity, messenger: BinaryMessenger)   // "app.pidroid/host"
// methods: takeRoute, folders, pickFolder, forgetFolder, pickExportTarget, exportTo(uri, passphrase), restoreBackup, processUptimeMs
// launchers (registered by MainActivity.onCreate, J2): OpenDocumentTree, CreateDocument("application/octet-stream"), OpenDocument
object Backup { fun export(ctx: Context, uri: Uri, passphrase: String): JSONObject; fun stageRestore(ctx: Context, uri: Uri): File }
```

- **HostChannel** runs every `Native` call on a single background executor and answers on the main thread; failures answer `error("host", <message>)` where the message is the JSON `message` (Task 1: for `exportTo` that is `AppError::user_message`, so `not_running` reads `PiDroid is not running. Open it and try again.`, C9), else `error`. `pickFolder`, `pickExportTarget` and `restoreBackup` launch the Activity Result contracts (J2: `OpenDocumentTree`, `CreateDocument("application/octet-stream")` with the suggested name `pidroid-backup.age`, `OpenDocument(arrayOf("*/*"))`) and answer from their callbacks; a cancelled picker answers `error("cancelled", …)` (`pickExportTarget` answers `null`). **Export asks for the passphrase after the picker (J3):** no passphrase exists while the picker is up. If the save picker's result reaches a recreated activity with no pending Dart call (the process died meanwhile), `HostChannel` turns it into the route `export:<uri>`, which `takeRoute`/`routes()` deliver; the shell then opens Backup with the passphrase prompt for that target, so the export is not dropped silently. The tree-pick logic (register, grant, undo a fresh pick on failure) and the export copy (to `cacheDir/export.age`, then to the URI, deleting the cache copy) move unchanged from the 1b `MainActivity` into `HostChannel`/`Backup`. `processUptimeMs` is `SystemClock.elapsedRealtime() - Process.getStartElapsedRealtime()`; Home logs `PidroidUi home_ms=<processUptimeMs>` once, after its first frame with the first `home()` value (Task 10 measures it).
- **Settings page** (a list of tiles): **Provider key** (password field, **Save** → `setProviderKey`; shows whether `anthropic` is in `secrets()`, and treats a `not_running` error from `secrets()` as "no key stored" (M6); the field is cleared after saving and never stored), **Permissions** (grants: capability, target, mode, scope, expiry; **Revoke**), **Activity** (`activity(200)`: time (`intl` `DateFormat`, P4), kind, one-line detail), **Budgets** (today's requests and bytes against limits, Durable usage from `usage_json` (models: input/output tokens and cost); two number fields, empty = unlimited; **Save** → `setBudgetLimits`), **Secrets** (names, origins, header; **Remove** with a confirm dialog), **Folders** (list, **Add folder** → `pickFolder`, **Forget**), **Backup** (**Export…** calls `pickExportTarget` first, then asks for the passphrase twice in a dialog, refuses mismatched or empty ones, and calls `exportTo`; **Restore…** with a plain confirm dialog `Restore replaces all of PiDroid's data. PiDroid will close and reopen.` (M11: the trusted confirmation is the native `RestoreActivity`)), **Diagnostics** (status, error, boot ms, service, next alarm).

- [ ] **Step 1: Write the failing tests** (`settings_test.dart`, with `FakeGateway` and `FakeHost`):
  - `key_saved_and_cleared`: entering `test-key` and **Save** calls `setProviderKey('test-key')` and empties the field.
  - `key_page_without_core`: `secrets()` throwing `UiError(code: 'not_running')` shows `No key stored`, not an error (M6).
  - `revoke_grant`; `budget_limits_roundtrip` (empty request field saves `requests: null`, `5` saves `5`); `remove_secret_confirms` (cancel does not call, confirm calls).
  - `folders_pick_and_forget`; `pick_error_shown` (`HostError('Could not add the folder')` shows the message).
  - `export_picks_then_asks` (J3): **Export…** calls `pickExportTarget` before any passphrase field appears; a `null` target ends quietly; with a target, a mismatch shows `The passphrases differ.` and does not call `exportTo`; matching calls `exportTo(uri, pass)` and shows its result.
  - `export_route_resumes` (J3): `FakeHost.takeRoute()` returning `export:content://x` opens Backup with the passphrase prompt for `content://x`.
  - `restore_confirms_first`.
  - `diagnostics_shows_status`.
  - `home_logs_cold_start_once`: with `FakeHost.processUptimeMs()` returning 420, the first `home()` value logs `PidroidUi home_ms=420` (captured with `debugPrint` overridden) and a second value logs nothing.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/settings_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it** (Dart pages, `ChannelHost`, Kotlin `HostChannel` and `Backup`).
- [ ] **Step 4: Verify.** Run `scripts/test.sh` (Flutter and Android steps). Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add ui && git commit -m "feat: settings for key, permissions, activity, budgets, secrets, folders and backup"`.

### Task 9: Unlock-required notification approvals

**Files:**
- Create: `ui/android/app/src/main/java/app/pidroid/notify/ApprovalNotifier.kt`, `ui/android/app/src/main/java/app/pidroid/notify/ApprovalReceiver.kt`
- Modify:
  - `core/pidroid-core/src/jni/bridge.rs` (`Platform::approvals` → `HostBridge.showApprovals`), `jni/mod.rs` (`answerApproval`), `jni/debug.rs` (op `pending`);
  - `HostBridge.kt`, `Native.kt`, `AndroidManifest.xml` (the receiver, not exported), `MainActivity.kt` (`POST_NOTIFICATIONS` through a `RequestPermission` launcher, J2; the route extra and `onNewIntent` → Dart, M1), `ui/android/app/build.gradle.kts` (`androidx.lifecycle:lifecycle-process:2.11.1`, J4), `ui/lib/host.dart` and `ui/lib/shell.dart` (`routes()`: a Kotlin→Dart `invokeMethod("route", …)` on the host channel; route `inbox` selects the Inbox, M1);
  - debug: `MockServer.kt` (scripted tool write), `ui/android/app/build.gradle.kts` (`anthropic_tool_write.sse` joins the debug assets), `SelfTest.kt` (suite `notify`);
  - `scripts/emulator-selftest.sh`: right after `create`, every suite grants the permission with `runcloud android permissions grant <emu> notifications --app app.pidroid.debug` (C4, C12).
- Test: the `notify` self-test suite; `ui/test/shell_test.dart` (`inbox_route_selects_inbox`)

**Interfaces:**
- Consumes: `Platform::approvals`, `App::answer_approval` (Task 4).
- Produces:

```kotlin
// Native
external fun answerApproval(id: String, allow: Boolean, scope: String): String   // scope once|1h|always; {"ok":true} or {"error","code"}
// HostBridge
fun showApprovals(json: String)   // [{"id","tool","title","text","onceAllowed"}]; Rust-written title and text
object ApprovalNotifier {
  const val CHANNEL = "approvals"
  fun show(ctx: Context, json: String)                       // keeps the last list; post(ctx, it, foreground())
  fun post(ctx: Context, json: String, foreground: Boolean)  // the testable core: posts only when !foreground
  fun foreground(): Boolean                                  // ProcessLifecycleOwner.get().lifecycle.currentState.isAtLeast(STARTED) (J4)
  fun build(ctx: Context, a: JSONObject): Notification       // separate for the self-test
}
class ApprovalReceiver : BroadcastReceiver()                 // extras id, allow; goAsync + background thread
```

```rust
// bridge.rs: title "PiDroid asks: {tool}", text = description
// debug op "pending" -> {"approvals":[{"id","taskId","tool"}]}
```

- **Behaviour:** `show` cancels notifications whose ids left the list and posts new ones (tag = id, `setOnlyAlertOnce`), only while the process is in the background. `ApprovalNotifier` registers a `DefaultLifecycleObserver` on `ProcessLifecycleOwner` once (from `Core.init`, main process only; J4): `onStop` re-posts the last list, `onStart` cancels them all. `ProcessLifecycleOwner` debounces the stop by 700 ms, so activity transitions do not flicker; the debug `SelfTestActivity` counts as foreground (accepted). The content intent opens `MainActivity` with extra `route = "inbox"` (immutable, explicit). Actions per Global Constraints, request codes distinct per (id, action). `ApprovalReceiver` calls `Native.answerApproval(id, allow, "once")` and cancels the notification on `ok` or `already_answered`; otherwise it leaves it and logs.
- **Mock (debug):** a request whose body contains `pidroid-tool-write` and no `tool_result` gets `anthropic_tool_write.sse`; every other request keeps `anthropic_hello.sse`.

- [ ] **Step 1: Write the failing tests.**
  - Self-test suite `notify`:
    - `approval_actions_require_unlock`: `ApprovalNotifier.build(ctx, {"id":"apr_test","tool":"write","title":"PiDroid asks: write","text":"…","onceAllowed":true})` has two actions, each `isAuthenticationRequired`, each `PendingIntent` `isImmutable` and targeting `ApprovalReceiver`; with `onceAllowed: false` only **Deny**.
    - `notification_answer_reaches_core`: with no grant on `/files`, debug op `turn {text:"pidroid-tool-write"}` returns `parked`; `pending` lists one approval; deliver the "Allow once" intent to `ApprovalReceiver` (call `onReceive` on a fresh instance with that intent); within 10 s `pending` is empty and the `vfs` op reads `/files/notes.md` as `hi`.
    - `shown_only_in_background`: `post(ctx, json, foreground = true)` posts nothing (`NotificationManager.activeNotifications` has no `approvals` entries); `post(…, foreground = false)` posts one per approval; `foreground()` is true while the self-test activity is started.
  - `shell_test.dart`: `inbox_route_selects_inbox` (`FakeHost.takeRoute()` returns `inbox`: the Inbox tab is selected).
- [ ] **Step 2: Run them and confirm they fail.** Run `scripts/emulator-selftest.sh notify` and `cd ui && flutter test test/shell_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Verify.** Run `scripts/emulator-selftest.sh notify` (expected `SELFTEST DONE passed=3 failed=0 expected=3`), `scripts/emulator-selftest.sh all` (expected: no regressions in the 1b suites) and `scripts/test.sh` (expected: PASS).
- [ ] **Step 5: Commit.** Run `git add core ui && git commit -m "feat: unlock-required approval notifications and the notification permission"`.

### Task 10: Emulator UI test, Home cold-start measurement and records

**Files:**
- Create: `ui/integration_test/app_test.dart`, `ui/integration_test/fixtures/hello_surface.json`, `docs/perf/2026-11-26-phase1c-home.md`
- Modify: `ui/pubspec.yaml` (`integration_test` from the SDK, dev), `scripts/emulator-selftest.sh` (suite `ui`), `ui/android/README.md` (owner Pixel checklist), this plan's "Rulings" if a measurement changes one.

**Interfaces:**
- Consumes: `RustGateway`, `PidroidShell` and every screen; the debug mock (Task 9).
- Produces: `scripts/emulator-selftest.sh ui`: runs `(cd ui && flutter pub get)` (C10), builds the debug APK with `-Ptarget=integration_test/app_test.dart -Ptarget-platform=android-x64`, keeps Task 9's `runcloud android permissions grant <emu> notifications --app app.pidroid.debug` (C12), launches the app (no deep link), and follows logcat for lines matching `flutter\s*: PidroidTest (.*)` (C15; the crash patterns stay) until `SELFTEST DONE`, with the 1b pass/fail rules.

- **The test file** uses `IntegrationTestWidgetsFlutterBinding.ensureInitialized()`, then `await RustLib.init()` once, and wraps each `testWidgets` in `pidroidTest(name, body)`, which prints `PidroidTest PASS <name> (<ms> ms)` or `PidroidTest FAIL <name>: <error>` and, from `tearDownAll`, `PidroidTest SELFTEST DONE passed=<p> failed=<f> expected=<n>`. Tests run in order on one data directory:
  1. `set_key_boots`: Settings → Provider key `test-key` → Diagnostics shows `running` within 20 s.
  2. `home_shows_pinned_surface`: `RustGateway().pinSurface(hello_surface.json)`; Home shows its text within 2 s.
  3. `approval_inline_allow_once`: send `pidroid-tool-write please` from the composer; Chat shows an `ApprovalCard` with `/files/notes.md` within 20 s; tap **Allow**; the `write` row turns done and the hello fixture's answer text appears.
  4. `inbox_empty_after_answer`: the Inbox shows `Nothing needs you.`
  5. `activity_lists_answer`: Settings → Activity contains `ApprovalAnswered`.
  6. `budget_roundtrip`: set the request limit to `500`, reopen Budgets, it reads `500`.
- **If the binding runs no tests without a test driver** (no `PidroidTest` line within 60 s of launch), replace the runner with a script that drives the same six steps through `runcloud android accessibility-tree`, `tap` and `type-text` (text widgets and text buttons are labelled by their text; icon-only buttons by their `tooltip`, Global Constraints; `FLAG_SECURE` blacks out screenshots, but the accessibility tree still works; since 2026-12-03 no screen sets `FLAG_SECURE`), keeping the same log grammar; record the switch in Rulings.
- **Home cold start:** push the **release** APK, `launch-app` with `--terminate-running` five times, read `PidroidUi home_ms=` from each run's logs. Record median and max in the perf doc with the 1 s target (spec §4, measured on the Pixel by the owner; emulator numbers are indicative). The release build's Home is empty (nothing in 1c pins outside the debug integration test), and the integration-test pin is measured on debug only: the perf doc says so (C16).

- [ ] **Step 1: Write the failing test.** Write `app_test.dart` and the `ui` suite in `scripts/emulator-selftest.sh`. Run `scripts/emulator-selftest.sh ui`. Expected: FAIL until the suite plumbing builds the right target (then the tests themselves should pass against Tasks 5–9).
- [ ] **Step 2: Make it pass.** Fix only what the run shows (selectors, timings, plumbing); any product defect gets its own failing widget or Rust test first, in the task that owns the code.
- [ ] **Step 3: Verify.** Run `scripts/emulator-selftest.sh ui`. Expected: `SELFTEST DONE passed=6 failed=0 expected=6`.
- [ ] **Step 4: Measure and record.** Run the cold-start loop; write `docs/perf/2026-11-26-phase1c-home.md` (table: emulator API 36 x86_64, release, median/max `home_ms`, APK size with Flutter; "Pixel: pending owner run"). Add to `ui/android/README.md`'s owner checklist: Home cold start on the Pixel empty, and with three surfaces (C16: install the debug `ui` test build on the Pixel, which pins a fixture surface, until Home holds three; export; restore that backup on `app.pidroid.dev`, which also exercises the digest-bound restore); an approval notification on the lock screen asks for unlock before it answers; `POST_NOTIFICATIONS` prompt on first run; a real-key turn from the Flutter composer; export, then restore with the digest check.
- [ ] **Step 5: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 6: Commit.** Run `git add ui scripts docs && git commit -m "test: emulator UI test for the shell; Home cold-start measurement and the device checklist"`.

---

## Rulings and spec interpretations

These are rulings made while writing this plan. Each says what it costs if wrong.

- **1c-R1 (surfaces.db minimal scope).** 1c creates the store, the trusted pin/unpin path and Home; `surface:write`, catalog-schema validation of writes and the conversation pin button arrive with their producers in 1d. *Cost: Home has no real content until 1d.*
- **1c-R2 (tool views later).** Fallback tool rows only; tool views and inline `render_ui` surfaces arrive in 1d with the first declarers, reusing `pidroidCatalog`, `AgentContentFrame` and `SurfaceView`. *Cost: none for 1c's tools (read/write/edit, `request_grant` have no views).*
- **1c-R3 (assembly in Rust).** The runtime pushes a compact shape; Rust caps, merges and joins tool calls to results. The feed is display data from untrusted code; nothing trusted derives from it. *Cost: Rust knows the compact shape (`ui-feed.ts`), not Durable's types.*
- **1c-R4 (one conversation).** The Chat tab is the root conversation until conversation-meta (1d). *Cost: none.*
- **1c-R5 (layout).** `android/` moves to `ui/android/` because Flutter's plugin loader takes the Flutter project as the Gradle root's parent. *Cost: one large move commit; 1b paths in old docs go stale.*
- **1c-R6 (restore stays native).** The restore confirmation is the native `RestoreActivity` in `:restore` with trusted styling, not a Flutter card (1b-R11, O12). *Cost: one screen outside Flutter.*
- **1c-R7 (notification answers).** Notifications offer only "Allow once" and "Deny" (once), each unlock-required; other scopes are chosen in the app. They are not posted while the app is in front. *Cost: an approval for `request_grant` (no once) can only be denied from the notification.*
- **1c-R8 (inert A2UI actions in 1c).** Home surface actions do nothing until the a2ui built-in defines the action turn (1d). *Cost: none; no producer exists.*
- **1c-R9 (renderer network).** All `http(s)` media in surfaces and Markdown show placeholders in 1c; the granted-origin fetch through Rust egress arrives with surfaces' producers in 1d (spec §7.3). *Cost: no remote images in 1c.*
- **1c-R10 (`/shared` listing asks).** Kept; tree names are user data, and picked trees grant their own prefix only (`shared_listing_asks`). *Cost: an agent that lists `/shared` gets one card.*
- **1c-R11 (dependencies, P2).** `CLAUDE.md`'s policy replaces 1b's "framework APIs only": Jetpack freely and preferred (1c adds `activity`, `lifecycle-viewmodel`, `lifecycle-process`, `core-ktx`); Flutter's embedding and plugins (`video_player`, from `a2ui_flutter`) bring their own AndroidX. *Cost: a larger APK.*
- **1c-R13 (Inbox notice grant, S2).** A `CapabilityRequired` notice offers **Allow for 1 hour** / **Always allow** in the Inbox, inside a `TrustedFrame`; spec §7.3 step 7 says "from Settings", and this is the same grant Settings would mint. *Cost: a broad (`Target::Any`) grant is one tap from the Inbox.*
- **1c-R14 (reset surface = Remove, S3).** With no surface writer in 1c, the spec's "reset surface" action on a surface that fails to render is **Remove**. *Cost: none until 1d adds a writer.*
- **1c-R15 (restore screen state, J1).** `RestoreActivity` is a `ComponentActivity` whose job and busy state live in a `ViewModel`; Back is an `OnBackPressedCallback` enabled only while idle. *Cost: two AndroidX artifacts.*
- **1c-R16 (Activity Result API, J2).** `MainActivity` is a `FlutterFragmentActivity`; pickers and the notification permission use Activity Result contracts. *Cost: Flutter's fragment embedding instead of the plain one.*
- **1c-R17 (export order, J3).** The save picker comes first, then the passphrase; a result delivered after process death resumes through the `export:<uri>` route. *Cost: one extra dialog step.*
- **1c-R18 (host channel, P4).** A hand-written `MethodChannel`, not `pigeon`. *Cost: the few methods' types are kept in sync by hand.*
- **1c-R19 (idle pumps, R6).** A `watch_home` pump whose Dart stream died notices at its next send, so each engine recreate may leave one idle task until Home changes. *Cost: tiny.*
- **1c-R12 (young pins).** `a2ui_flutter` 0.5.0 / `a2ui_core` 0.9.0 (2026-11-23) are the spec's pins and the first to support A2UI 1.0; Flutter 3.50.1 (2026-11-20) is a hotfix of 3.50.0. *Cost: if a defect shows up, fall back to Flutter 3.50.0 (same Dart); the A2UI pins have no 1.0-capable fallback.*

## Later plans

- **1d, built-ins** (unchanged), plus: the Inbox's faulted-task **Retry** (S4); A2UI conformance fixtures with `render_ui` (S5); `surface:write` with catalog-schema validation of surface writes; the conversation's **Pin to Home**; inline `render_ui` surfaces and tool views in the conversation view; A2UI actions as turns; egress-backed images for surfaces; conversation list (conversation-meta); composer attachments, share-in and model picker.
- **Settings for models and extensions** arrive with their phases (extensions in Phase 2, on-device models in Phase 3), as do Diagnostics' task graph and spans (spec §7.11).
- **A later phase (owner, 2026-11-26):** escaped rendering of Cf characters on approval cards, replacing the blanket refusal in fs paths and URLs.
- **Phase 2 entry conditions** (cumulative, from 1a/1b) are unchanged.
