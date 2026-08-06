# UIDT download engine — design

**Date:** 2026-08-06
**Status:** Approved, pending implementation plan
**Supersedes (Android transfer engine only):** [`2026-08-05-download-plugin-network-state-redesign-design.md`](2026-08-05-download-plugin-network-state-redesign-design.md) (PR #104). That redesign's classification model (`classifyStatus`, the 7-value status enum minus `blocked_size_cap`, `DownloadRequestStore`) carries forward conceptually; this spec replaces the underlying `DownloadManager` transport with a custom engine.

## Background

PR #104 fixed classification/persistence/`forceResume` on top of Android's `DownloadManager`, but `DownloadManager` itself has repeatedly fallen short for PiDroid's needs:

1. Custom persistence (`DownloadRequestStore`) was already required because `DownloadManager`'s own bookkeeping wasn't enough.
2. `DownloadManager` cannot resume a download when forcing it over metered data — no in-place request mutation API exists, so PR #104's `forceResume` had to cancel-and-recreate from zero, with a data-loss warning.
3. `DownloadManager`'s notification cannot be customized to deep-link into the app.

Google's own guidance (User-Initiated Data Transfer, UIDT, `JobInfo.setUserInitiated(true)`, API 34+) explicitly steers long-duration, ideally-uninterruptible transfers like PiDroid's model downloads away from `WorkManager` and toward either `DownloadManager` or a custom UIDT-based engine. Given `DownloadManager`'s accumulated limitations above, this spec migrates to a custom engine.

`minSdk` bumps to 34. Acceptable — the target device (Pixel 10 Pro) ships API 36, well above the UIDT floor.

## Scope

Full replacement of the Android transfer engine in `tauri-plugin-file-downloader`. No `DownloadManager` fallback path for older API levels. Desktop stays `UNSUPPORTED_PLATFORM` (already fully stubbed today — not a regression). iOS is out of scope: it will eventually need its own `URLSession`-background-session implementation (Swift-side, analogous structure to this Kotlin plugin), sharing only the wire-level contract (guest-js/Rust types), not the transfer engine — Rust/`reqwest` code does not solve iOS's backgrounding constraint, so there was never a reuse opportunity there regardless of the Android engine's language choice.

## Architecture

Two Android processes, where today there is one:

```
Main process (existing)              Download process (new, :downloader)
──────────────────────               ─────────────────────────────────
DownloaderPlugin.kt (thin client)    DownloadEngineService (bound Service
  binds to DownloadEngineService       + UIDT JobService)
  forwards DownloadEvent to Rust     OkHttp transfer loop (Range/If-Range
  via existing Channel<DownloadEvent>   resume, progress via ForwardingSource)
  (unchanged Rust/guest-js surface)  DownloadRequestStore (persistence,
                                        now owned here — SharedPreferences/
                                        JSON, same shape as PR #104 + resume
                                        fields)
                                      ConnectivityManager-based classification
                                        (ported from PR #104's classifyStatus)
                                      Notification (plain initially; deep-link
                                        customization deferred, see Non-Goals)
```

**Why a separate process:** UIDT jobs have no `onStopJob()` guarantee — a user tapping "Stop" in the Android Task Manager kills the entire process the job runs in, with no callback. `AgentService` already runs same-process with `MainActivity` (confirmed via the manifest — no `android:process` attribute), so a same-process download `JobService` would mean a stuck-download force-stop kills the whole running app, including any active chat session. Isolating the download engine into its own process (`android:process=":downloader"`) means a force-stop only kills the download.

**Why Kotlin/OkHttp over Rust/reqwest for the transfer loop:** `reqwest` is already a Rust dependency (used by `llm_request.rs` for LLM provider traffic and `net_fetch.rs` for the JS tool's sandboxed fetch), which made Rust reuse tempting. But the reuse case doesn't hold up: desktop's download engine is 100% stubbed today (no code to share), and iOS's backgrounding model requires `URLSession` background sessions regardless of what language the Android engine uses — there's no Rust code an iOS implementation could share either way. With cross-platform reuse off the table, Kotlin/OkHttp wins on matching Google's own UIDT reference approach and avoiding an extra JNI bridge layer for cross-process cancellation semantics.

**Why hand-rolled Range/resume instead of a library:** researched the current Android download-library landscape (see Appendix: Library Research). Every general-purpose "download manager" library (Fetch, FileDownloader, PRDownloader, Ketch, Byte-Stream, OkDownloader) is either dead (2+ years, several 7 years) or architecturally wrong (WorkManager-based, predates UIDT's execution model). No viable narrowly-scoped "just Range-resume" library exists either — Range/`If-Range`/206-vs-200 handling is always bundled inside those same abandoned full-package libraries. The one thing that's both current and narrowly-scoped is `square/okhttp`'s own official `Progress.java` recipe (a `ForwardingSource`-wrapped `ResponseBody` for progress callbacks) — not a dependency, reference code living inside OkHttp's own actively-maintained repo. The Range/`If-Range` request logic itself is a small, standard HTTP pattern (~100-150 lines total for the whole resume implementation), well within what's reasonable to own directly rather than adopt a library for.

## Components

### `DownloadEngineService` (new)

`android:process=":downloader"`. A UIDT `JobService` (`onStartJob`/`onStopJob`) that is also a bound `Service` exposing a `Messenger`-based two-way channel to the main process. `onStartJob` launches the OkHttp transfer loop on a coroutine scoped to the job's lifetime. The bound interface accepts commands (`startDownload`, `forceResume`, `forceRestart`, `cancel`) from the main process and pushes `DownloadEvent`-shaped updates back over the same channel.

### Transfer engine

Plain OkHttp, hand-rolled per the research above.

- **Before every attempt** (initial start, resume, or retry): check the request's persisted `allowMetered` flag against the current `NetworkCapabilities` from `ConnectivityManager`. If not satisfiable, skip the network call entirely and report `blocked_metered`/`blocked_no_network` directly — no wasted request, no reactive discovery.
- **Resume, when partial bytes exist:** send `Range: bytes=<offset>-` plus `If-Range: <etag-or-last-modified>` in the same request. The server resolves "did the file change" for us: `206 Partial Content` means the validator still matched and only the remaining bytes come back (append to the existing partial file); `200 OK` means either the validator didn't match or the server doesn't support ranges — discard the partial file and restart at byte 0. No separate validator-mismatch-detection step needed.
- **Progress:** wrap the response body's `okio.BufferedSource` in a `ForwardingSource` (per OkHttp's own recipe) that counts bytes as they stream. Pushed live over the bound-service channel; persisted to `DownloadRequestStore` on a throttle (every few seconds or every few MB, not every chunk) — a process kill loses at most a small amount of resume precision (a few redundant KB re-downloaded on next resume), never correctness.

### `DownloadRequestStore` (relocated, extended)

Owned by the download process now (cross-process `SharedPreferences` access has real hazards on modern Android — `MODE_MULTI_PROCESS` has been unreliable/deprecated since N, so a single-owner-process model is safer than shared access). Same JSON-blob-in-`SharedPreferences` shape as PR #104, plus `bytesDownloaded` and `etag`/`lastModified` for resume state. Orphan sweep at construction, same as today, now running in the download process.

### `DownloaderPlugin.kt` (main process, shrinks to a thin client)

Binds to `DownloadEngineService` on first use. On connect, requests a full state snapshot (covers app-relaunch reattachment — replaces PR #104's `listDownloads()`-based boot-reattach path, which was built around polling `DownloadManager`'s cursor and no longer applies). Forwards commands and events 1:1 across the existing Rust `Channel<DownloadEvent>` boundary. Rust (`models.rs`/`lib.rs`/`mobile.rs`) and guest-js stay structurally the same shape — this is an internal engine swap behind the same command surface, not a wire rewrite (see Wire Contract Changes for the few real differences).

### Classification

`ConnectivityManager`-based logic ported conceptually from PR #104's `classifyStatus`, now living in the download process (it needs live `NetworkCapabilities` access to make the pre-attempt check above, so it belongs alongside the transfer loop rather than in the main-process thin client).

### Notification

UIDT requires posting a notification when the job starts (system-enforced, same obligation as a foreground service). A plain, non-custom notification (title/progress bar, default tap-to-open-app behavior) ships as part of this migration. Deep-linking it into `LocalModelSection` is deferred — see Non-Goals.

## Wire contract changes

The guest-js/Rust command surface is structurally unchanged (same `start_download`/`cancel_download`/`list_downloads`/event-channel shape). Real differences:

- **Status enum drops `blocked_size_cap`.** That value represented `DownloadManager`'s internal `PAUSED_QUEUED_FOR_WIFI` size-over-mobile cap — an artifact of `DownloadManager`'s own auto-queueing behavior. With a self-implemented engine that decides metered-eligibility itself before every attempt, there's no equivalent state to report.
- **`forceResume(downloadId)` now means true resume.** Range-based, using persisted offset + validator — no data loss, no warning needed in the UI. This directly fixes original pain point #2 (PR #104's `forceResume` was cancel-and-recreate only because `DownloadManager` left no other option).
- **New `forceRestart(downloadId)`.** Discards persisted resume state, restarts from byte 0. Keeps the data-loss-warning UX from PR #104, now scoped to the narrower "resume is stuck or the partial file is corrupted, give up and start over" case — this is what satisfies the original requirement to allow forcing a retry-skip with a data-loss warning, just as a distinct, rarer operation rather than the only available one.
- **`DownloadEvent` progress carries real `bytesDownloaded`/`totalBytes` throughout the transfer**, not just at completion — directly available from the streaming response body, needed for a live progress bar during a multi-minute transfer.

## Error handling & edge cases

- **Server doesn't support ranges** (`200` instead of `206`, or no `Accept-Ranges`): automatic fallback to restart-from-zero, no user-visible difference from a fresh download.
- **Validator mismatch** (`ETag`/`Last-Modified` changed server-side): same fallback path — treated as "file changed," partial discarded, restart from zero.
- **Main process not running when a download completes or fails:** the notification is the source of truth regardless of main-process state (posted by the download process directly); the main process reconciles via the snapshot-on-bind when it next launches.
- **Download process force-stopped mid-transfer** (via Task Manager or otherwise): partial file + persisted resume state (throttled, so at most a few seconds stale) survive on disk. Recovery goes through the same `retrying`/`blocked_*` classification and `forceResume` path as any other interruption — no special case needed.
- **Device reboot:** same recovery path as PR #104 — persisted store survives, orphan sweep on next `DownloadEngineService` construction reconciles against what's actually on disk.

## Testing strategy

There is currently no Kotlin-side JUnit unit-test setup anywhere in this plugin (verified — only the Android emulator suite exercises Kotlin code today). The Range/`If-Range`/206-vs-200 decision matrix and the classification logic are pure, deterministic functions well suited to fast local tests rather than only being exercised through the full emulator suite.

1. **New: Kotlin JUnit unit tests** (new test infrastructure for this plugin) — Range-header construction, 206/200 branching, `classifyStatus` decision matrix, all as pure-function tests, no emulator needed.
2. **Vitest unit tests** — Rust wire types, guest-js bindings, `LocalModelSection.tsx` state/handlers (same pattern as PR #104).
3. **Playwright E2E** — UI-level coverage of the `forceResume`/`forceRestart` distinction, same pattern as PR #104's `local-model-settings.spec.ts`.
4. **Android emulator** (required — this touches process isolation, real cross-process IPC, and Android fs/network semantics per `AGENTS.md`'s layer-3 policy): bound-service connect/reconnect, cross-process force-stop recovery, true Range-resume against a real partial download, airplane-mode/metered-network toggling (extending the existing `setWifiEnabled`/`setAirplaneMode` emulator helpers from PR #104).

## Migration

Straight cutover — no compatibility fallback to maintain. `DownloadRequestStore`'s schema/orphan-sweep pattern carries forward conceptually, just relocated to the new process. No user-facing data migration: any in-flight `DownloadManager` download at upgrade time will show as orphaned/gone, which is acceptable since these are re-downloadable model files, not irreplaceable data.

## Non-goals / explicitly deferred

- **Notification deep-linking into `LocalModelSection`.** Nice-to-have, not required for the core engine migration to be useful and mergeable. Ship a plain notification (default tap-to-open-app behavior) with this migration; deep-linking can follow as a fast-follow if it turns out to be low-effort, or stay deferred indefinitely if it requires more plumbing than expected. Explicitly lowest priority — do not let it block or delay the rest of this work.
- iOS implementation (separate future spec).
- Any `DownloadManager` compatibility fallback for pre-API-34 devices.
- True parallel/multi-connection downloading (splitting one file across multiple concurrent range requests) — not something any of the original motivations called for; single-stream resume is sufficient.

## Appendix: library research

Checked commit history directly (not just README claims) for every current Android resumable-download library candidate:

| Library | Stars | Last real commit | Verdict |
|---|---|---|---|
| Fetch (tonyofrancis) | 1.8k | 2019-06-24 | Dead ~7 years |
| FileDownloader (lingochamp) | 11.1k | 2019-11-08 | Dead ~7 years (most historically popular option) |
| PRDownloader (amitshekhariitbhu) | 3.4k | 2025-03-05 (real); Jan 2026 entry is README-only | Not actively triaged (128 open issues vs. 1 open PR) |
| Ketch (khushpanchal) | 579 | 2026-01-10 (one small bugfix), dormant since 2025-03-14 before that | WorkManager-based — architecturally wrong fit regardless of maintenance level |
| Byte-Stream | 25 | 2024-11-21 | Alpha-only, effectively abandoned |
| OkDownloader (ydxlt) | 45 | 2023-08-01 | Small, abandoned |

No viable adoption candidate. `square/okhttp`'s own `Progress.java` recipe (reference code, not a dependency, lives inside OkHttp's actively-maintained repo) is the starting point for the progress-tracking half; Range/`If-Range` resume logic is hand-rolled per the Transfer Engine section above.
