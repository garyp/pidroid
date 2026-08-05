# Download plugin: proper network-aware status, persisted across restarts

## Context

`docs/superpowers/specs/2026-08-03-force-cellular-model-download-design.md` shipped (PR #100) a feature letting a user force a Wi-Fi-blocked model download to proceed over cellular. It doesn't work on a real device: on modern Android, a `DownloadManager` request requiring an unmetered network, with only cellular available, does not reliably reach `STATUS_PAUSED` with reason `PAUSED_QUEUED_FOR_WIFI` — the mechanism the whole feature was gated on. It can sit in `STATUS_PENDING` ("waiting to start") indefinitely instead, which `DownloaderPlugin.kt`'s `statusToString()` already collapses into `"running"`, so `reason` is never even read. Confirmed from AOSP's own `DownloadManager.java` Javadoc: `PAUSED_QUEUED_FOR_WIFI` is documented as firing specifically when "the download **exceeds a size limit** for downloads over the mobile network" — a distinct, legacy mechanism, not the general "this request disallows metered networks" case. The mocked unit/E2E tests never caught this because they fabricate `reason` directly and never touch a real `DownloadManager`.

This spec redesigns how the plugin reports download state, moving all network-awareness and pause-classification logic into `tauri-plugin-file-downloader` (Kotlin), so PiDroid's UI only ever consumes a small, high-level, already-classified status — never raw `DownloadManager` reason strings or `ConnectivityManager` capabilities. It also adds a "force resume now" plugin command (replacing the UI-driven cancel-then-restart), and persists what the plugin needs to remember per download so both classification and force-resume keep working across app and device restarts.

## Goals

1. Correctly detect "this download can't proceed because it needs an unmetered network and only a metered one is available" on real Android, using a mechanism that doesn't depend on `DownloadManager`'s own (undocumented-for-this-purpose) status transitions.
2. Also correctly detect Android's *actual* `PAUSED_QUEUED_FOR_WIFI` case (the real size-over-mobile-network cap) as its own distinct, non-actionable state — the earlier implementation misapplied this reason to the wrong scenario.
3. Distinguish "blocked, nothing to do" (no network at all) from "blocked, but forcing would help" (metered available, not permitted) from "just waiting, will resolve on its own" (queued / transient retry).
4. Let the user force a stuck download to resume immediately — either because it needs metered permission, or just to skip a retry backoff — via one plugin-owned action, with a clear warning that this restarts from zero (confirmed: cancelling to change `allowMetered` unavoidably discards partial progress, since `DownloadManager`'s destination-URI check rejects a new request pointed at a path that still has a file, and resumability only exists for a row that was never removed).
5. Persist everything the plugin itself needs to remember (per-download `allowMetered` and the original request, so `forceResume` can recreate it) so this all keeps working after an app restart or device reboot — `DownloadManager`'s own rows already survive both; our bookkeeping needs to as well.
6. Keep all of this — network status, request-flag tracking, pending/paused interpretation, force-resume mechanics — inside the plugin. `LocalModelSection.tsx` should only ever branch on a final enum value.

## Non-goals

- Migrating off `DownloadManager` (e.g. to WorkManager + a hand-rolled HTTP client). Android's own docs recommend WorkManager for constraint-scheduled work, but it doesn't do file transfer — `DownloadManager` still gives us resumable transfer, process-death survival, and system notifications for free, which is why this plugin uses it (see its own file header). Out of scope.
- Any true in-place resume across a `forceResume` call. Confirmed impossible with `DownloadManager`'s public API (see Goal 4) — this is a documented, accepted limitation, not a gap to close.
- A global "always allow cellular" setting, or a proactive checkbox before download start. Same reasoning as the original spec's non-goals: only react once a download is actually stuck.

## Design

### 1. New wire status enum

`DownloadEvent`/`DownloadEntry`'s `status` field changes from `"running" | "paused" | "complete" | "failed"` to:

```
"running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "blocked_size_cap" | "complete" | "failed"
```

- **`running`** — `DownloadManager` reports `STATUS_RUNNING`. No further classification needed; if it's running, it's demonstrably not blocked by anything.
- **`queued`** — `STATUS_PENDING` (not yet started), or `STATUS_PAUSED` with a reason that isn't retry-backoff and isn't network-related (`PAUSED_UNKNOWN`), while nothing is actually blocking it (see classification below). Nothing for the user to do; matches how a brand-new download briefly looks before its first byte today.
- **`retrying`** — `STATUS_PAUSED` with native reason `PAUSED_WAITING_TO_RETRY` (a transient HTTP/network error, `DownloadManager`'s own backoff-then-auto-resume). Actionable: the user can force an immediate restart instead of waiting, at the cost of losing progress (Goal 4).
- **`blocked_metered`** — stalled (`PENDING` or `PAUSED`), this specific download's own request disallowed metered data, and `ConnectivityManager` reports the only currently active network is metered. Actionable: force-resume with metered allowed.
- **`blocked_no_network`** — stalled, and `ConnectivityManager` reports no usable active network at all. Not actionable — forcing anything wouldn't help since there's nothing to download over.
- **`blocked_size_cap`** — `STATUS_PAUSED` with native reason `PAUSED_QUEUED_FOR_WIFI` (Android's *actual* size-over-mobile-network cap, confirmed from AOSP Javadoc — a device/carrier-level policy, independent of our own `allowMetered` flag). Not actionable — this is enforced above the app's own permission and forcing metered again (it may already be allowed) won't change it.
- **`complete`**, **`failed`** — unchanged in meaning. `reason` (still present, still only populated for `"failed"`) keeps carrying `DownloadManager`'s native `ERROR_*` string for genuine transfer failures — nothing about that path changes.

`reason` is no longer used for anything except a genuine `"failed"` event. Every pause/block distinction that used to require the caller to interpret a `DownloadManager` reason string is now a first-class status value.

### 2. Classification logic — `DownloaderPlugin.kt`

Today, `cursorToEntry` (feeding both `listDownloads()`'s `DownloadEntryPayload` and, via `queryEvent`, the poller's `DownloadEventPayload`) only computes the coarse status; `queryEvent` alone additionally layers a conditional `reason` read on top, which is why a `listDownloads()` row from a boot-time reattach never carried a reason and the UI had to wait for the first poll tick to catch up (see the whole-branch review of the original feature, finding #7). Since this redesign retires `reason` from that role entirely (it now only carries genuine `DownloadManager` error codes for `"failed"`), classification can move into `cursorToEntry` itself and be shared by both entry points — `DownloadEntry` and `DownloadEvent` become symmetric, both always carrying the fully classified status, closing that gap as a side effect rather than leaving it as an accepted limitation.

Runs once per `cursorToEntry` call, only when raw `COLUMN_STATUS` is `STATUS_PENDING` or `STATUS_PAUSED` (running/complete/failed pass through unchanged, as today):

```kotlin
val nativeReason = if (rawStatus == STATUS_PAUSED) readColumnReason(cursor) else null
val requestAllowsMetered = loadMetadata(downloadId)?.allowMetered ?: false
val availability = currentMeteredAvailability() // NO_NETWORK | METERED_ONLY | UNMETERED_AVAILABLE

status = when {
    nativeReason == DownloadManager.PAUSED_QUEUED_FOR_WIFI -> "blocked_size_cap"
    nativeReason == DownloadManager.PAUSED_WAITING_TO_RETRY -> "retrying"
    availability == NO_NETWORK -> "blocked_no_network"
    availability == METERED_ONLY && !requestAllowsMetered -> "blocked_metered"
    else -> "queued"
}
```

Order matters: the native `PAUSED_QUEUED_FOR_WIFI`/`PAUSED_WAITING_TO_RETRY` checks run first because they're `DownloadManager`'s own authoritative signal for a specific, real mechanism — no need (or ability) to second-guess those with our own network check. The network-derived branches only apply to the remaining, otherwise-unexplained pending/paused cases, which is exactly the gap the original design got wrong (assuming `PAUSED_QUEUED_FOR_WIFI` covered the general disallowed-network-type case too).

`requestAllowsMetered` defaults to `false` when unknown (matches `startDownload`'s own real default of `args.allowMetered ?: false` — the safe assumption when persisted metadata is somehow missing, rather than silently hiding the block).

**Network check** (`currentMeteredAvailability`): a plain synchronous read inside the existing 200ms poll loop — `connectivityManager.getNetworkCapabilities(connectivityManager.activeNetwork)` — not a registered `NetworkCallback`. The poll loop already exists at this cadence for `DownloadManager` itself; a callback would add a second lifecycle to manage (register/unregister, thread-safety between the callback and the polling coroutine) for a case where at most one or two downloads are ever being watched at once. `NO_NETWORK` when there's no active network or it lacks `NET_CAPABILITY_INTERNET`; `UNMETERED_AVAILABLE` when the active network has `NET_CAPABILITY_NOT_METERED`; `METERED_ONLY` otherwise.

### 3. Persistence — `DownloaderPlugin.kt`

New in-memory-plus-persisted metadata, one entry per `downloadId`, holding everything needed to (a) classify correctly and (b) recreate the request in `forceResume`:

```kotlin
private data class DownloadRequestMetadata(
    val url: String,
    val relativePath: String,
    val headers: Map<String, String>?,
    val allowMetered: Boolean,
    val title: String?,
    val description: String?,
)
```

Stored as one JSON blob (a `downloadId -> DownloadRequestMetadata` map) under a single `SharedPreferences` key, in the plugin's own private prefs file (`ctx.getSharedPreferences("pidroid_downloader_state", Context.MODE_PRIVATE)`). Loaded once at plugin construction into an in-memory `ConcurrentHashMap` (avoids a disk read on every poll tick); every mutation (`startDownload` writing a new entry, `forceResume` replacing one, `removeById`/terminal-status cleanup deleting one) updates the in-memory map and rewrites the full JSON blob to `SharedPreferences` in the same call — small enough (a handful of downloads at most, each a few hundred bytes) that whole-blob rewrite is simpler and safer than incremental diffing, and `SharedPreferences.Editor.apply()` is async/non-blocking on the calling thread.

This is plain Android app-private storage — survives process death and device reboot as long as the app isn't uninstalled or has its data cleared, the same durability `DownloadManager`'s own rows already have. No new dependency: `org.json.JSONObject`/`JSONArray` (built into the Android SDK) is sufficient for this shape; no need for a serialization library.

**Cleanup**, so this never grows unbounded: remove a `downloadId`'s entry when its row is explicitly removed (`removeById`, covers plain Cancel, Delete-after-verify, and `forceResume`'s internal cancel of the old id) and when the watcher observes a terminal status (`"complete"` or `"failed"`) — a successful or genuinely-failed download never needs `forceResume` again. Also sweep defensively at plugin construction: drop any persisted entry whose `downloadId` no longer has a matching `DownloadManager` row at all (mirrors the app-level `findOrphanedDownloads` pattern already used in `src/local-llm/orphan-sweep.ts`, applied at the plugin's own layer this time).

### 4. New command — `forceResume`

One plugin-owned action for both actionable states (`blocked_metered` and `retrying`) — the UI doesn't need to know or care which one it's dealing with:

```kotlin
@InvokeArg
class ForceResumeArgs {
    var downloadId: Long = 0
    lateinit var onEvent: Channel
}

@Command
fun forceResume(invoke: Invoke) {
    val args = invoke.parseArgs(ForceResumeArgs::class.java)
    val original = loadMetadata(args.downloadId) // same accessor cursorToEntry's classification reads
        ?: run { invoke.reject("no persisted request metadata for downloadId ${args.downloadId} — cannot force-resume (app data may have been cleared, or this download predates the update)"); return }

    val currentStatus = queryEvent(args.downloadId)?.status
    val forceAllowMetered = currentStatus == "blocked_metered"

    cancelInternal(args.downloadId) // same body as removeById, extracted so this doesn't also invoke.resolve()

    val updated = original.copy(allowMetered = original.allowMetered || forceAllowMetered)
    val newId = enqueueDownload(updated) // shared with startDownload's own enqueue path
    persistMetadata(newId, updated)
    removeMetadata(args.downloadId)
    startWatching(newId, args.onEvent)
    invoke.resolve(JSObject().put("downloadId", newId))
}
```

`forceAllowMetered` only flips `allowMetered` to `true` when the download was actually classified `blocked_metered` at the moment of the call — for `retrying`, `allowMetered` is carried over unchanged (a retry-backoff skip isn't a statement about network permission). Re-deriving `currentStatus` from a fresh `queryEvent` (rather than trusting a stale value the caller might have cached) keeps this correct even if the state changed between the button rendering and the click landing.

`startDownload`'s existing enqueue logic (temp-path derivation, containment check, `Request` construction) is factored into a shared private `enqueueDownload(metadata)` so `forceResume` doesn't duplicate it.

If `original` is missing (persisted metadata lost — data cleared, or a download that predates this update, mid-flight across the app upgrade), reject with a clear error rather than guessing; the UI shows this as a failure notice, same posture as any other force-action failure. This is a narrow, honest edge case, not a silent failure.

### 5. Rust — `models.rs`, `lib.rs`, `mobile.rs`, `desktop.rs`

- `DownloadEvent`/`DownloadEntry`'s `status: String` doc comment updates to the new 7-value set (still a plain `String` on the wire — Rust doesn't need its own enum for a value it only passes through).
- New Tauri command `force_resume`, mirroring `watch_download`'s shape (`download_id: i64, on_event: Channel<DownloadEvent>`) but returning `StartDownloadResponse` (a `download_id`) like `start_download` does, since the id changes:

```rust
#[tauri::command]
async fn force_resume<R: Runtime>(
    app: AppHandle<R>,
    download_id: i64,
    on_event: Channel<DownloadEvent>,
) -> std::result::Result<StartDownloadResponse, String> {
    app.file_downloader().force_resume(download_id, on_event).map_err(Into::into)
}
```

Registered in `init()`'s `generate_handler!` list alongside the existing commands.

- `mobile.rs`: `FileDownloader::force_resume`, a thin `run_mobile_plugin("forceResume", ...)` forward, same pattern as every other method in that file.
- `desktop.rs`: `force_resume` returns `Err(Error::Message(UNSUPPORTED_PLATFORM.into()))`, same as every other real-download operation there.

### 6. guest-js — `guest-js/index.ts`

```ts
export interface DownloadEvent {
  downloadId: number;
  status: "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "blocked_size_cap" | "complete" | "failed";
  bytesDownloaded: number;
  totalBytes: number;
  reason?: string; // only ever populated for status === "failed" now
  absolutePath?: string;
}

export async function forceResume(
  downloadId: number,
  onEvent: (e: DownloadEvent) => void,
): Promise<{ downloadId: number }> {
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:file-downloader|force_resume", { downloadId, onEvent: channel });
}
```

`startDownload`'s own signature is unchanged — `allowMetered` stays exactly as it is today (still needed for the very first `startDownload` call, before anything is stuck).

### 7. PiDroid UI — `src/ui/LocalModelSection.tsx`

This is where the design gets *simpler* than what shipped:

- `EntryRuntimeState`'s `"downloading"` variant drops `reason?: string` and `allowMetered?: boolean` entirely, replacing both with the plugin's own status:

```ts
| { status: "downloading"; downloadState: "running" | "queued" | "retrying" | "blocked_metered" | "blocked_no_network" | "blocked_size_cap"; downloadId: number; bytesDownloaded: number; totalBytes: number; notice?: string }
```

  (`"complete"`/`"failed"` from the wire still route to the existing `"verifying"`/`"ready"`/idle-with-notice states exactly as today — only the in-progress bucket's shape changes.)

- `handleDownloadEvent` copies `event.status` straight into `downloadState` — no more `reason`/`allowMetered` threading through parameters. The exported `PAUSED_QUEUED_FOR_WIFI` constant, and every reference to it, is deleted (`LocalModelSection.tsx:149, 1160, 1383, 1398` on `main` as of this spec) — there's no reason string left in this file to match against.

- `startEntryDownload`'s `allowMetered` parameter (added in the original spec) is removed — the only two ways a download starts now are: fresh, via `startDownload` with whatever `allowMetered` the catalog/HF-token logic already determines (unchanged from before this feature existed), or via `forceResume`, which the plugin drives entirely.

- New handler, replacing `handleForceCellular`'s cancel-then-restart body:

```ts
async function handleForceResume(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
  const key = slotKey(entry.id, preferred.soc);
  const current = entryStates[key];
  if (!current || current.status !== "downloading" || current.downloadId === PENDING_DOWNLOAD_ID) return;
  if (current.downloadState !== "blocked_metered" && current.downloadState !== "retrying") return;
  try {
    const { downloadId } = await forceResume(current.downloadId, (event) => handleDownloadEvent(entry, preferred, event));
    writeActiveDownloadId(entry.id, preferred.soc, downloadId);
  } catch (err) {
    setEntryStates((prev) => ({
      ...prev,
      [key]: { ...current, notice: `Couldn't restart the download: ${err instanceof Error ? err.message : String(err)}` },
    }));
  }
}
```

  No `cancelDownload` call from the UI at all anymore — the plugin does that internally.

- Render, replacing the two `PAUSED_QUEUED_FOR_WIFI`-gated blocks:

```tsx
{state.downloadState === "blocked_metered" && (
  <>
    <span className="settings-hint" data-testid={`local-model-wifi-wait-${testIdSuffix}`}>
      Waiting for Wi-Fi
      {state.bytesDownloaded > 0 && " — restarting over cellular begins the download again from the start"}
    </span>
    <button type="button" data-testid={`local-model-force-cellular-${testIdSuffix}`} onClick={() => void handleForceResume(entry, slot)}>
      Download over cellular data anyway
    </button>
  </>
)}
{state.downloadState === "retrying" && (
  <>
    <span className="settings-hint" data-testid={`local-model-retrying-${testIdSuffix}`}>
      Having trouble downloading
      {state.bytesDownloaded > 0 && " — restarting begins the download again from the start"}
    </span>
    <button type="button" data-testid={`local-model-retry-now-${testIdSuffix}`} onClick={() => void handleForceResume(entry, slot)}>
      Restart now
    </button>
  </>
)}
{state.downloadState === "blocked_no_network" && (
  <span className="settings-hint" data-testid={`local-model-no-network-${testIdSuffix}`}>No internet connection</span>
)}
{state.downloadState === "blocked_size_cap" && (
  <span className="settings-hint" data-testid={`local-model-cellular-blocked-${testIdSuffix}`}>
    Your device or carrier won't allow a download this large over cellular
  </span>
)}
```

  `"queued"` and `"running"` render identically to each other today (plain progress bar) — per the brainstorming discussion, giving `"queued"` its own "Queued…" copy instead of a bare progress bar is a reasonable follow-on but not required by this spec; noted as an easy future tweak, not blocking.

## Testing

1. **Kotlin unit-level reasoning is not testable in this codebase's suites** (no local JVM/Robolectric test harness exists for this plugin — confirmed by the absence of one in `src-tauri/plugins/tauri-plugin-file-downloader/android/`). Correctness of the classification algorithm and persistence round-trip is verified on the real Android emulator (layer 3) instead — this is exactly the "passes unit tests, fails on real hardware" bug shape the original feature hit, so emulator coverage is not optional here.
2. **Unit (vitest)**: `tests/local-model-force-cellular.test.tsx` is rewritten to drive the new `downloadState` values directly (no more synthetic `reason`/`allowMetered` on mock events) — covers: `blocked_metered` shows hint+button, `retrying` shows hint+button, `blocked_no_network`/`blocked_size_cap` show their message with no button, `handleForceResume` calls the new `forceResume` guest-js function (not `cancelDownload`+`startDownload`) and updates `downloadId` from its response, a `forceResume` rejection shows a notice and leaves the row in place.
3. **Playwright E2E**: `tests/e2e/local-model-settings.spec.ts`'s mock (`tests/e2e/fixtures/tauri-mock.ts`) gains a `plugin:file-downloader|force_resume` handler (cancels the old mock channel, assigns a new mock `downloadId`, registers a new channel) so the existing "metered-blocked path"/"terminal blocked path" tests can be rewritten against the new command instead of asserting on `cancel_download` + `start_download` call pairs. Add one new test for `retrying` → "Restart now".
4. **Android emulator** (`npm run test:android`, targeted at a new/extended `tests/android/file-downloader.spec.ts` case): this is the layer that actually exercises real `DownloadManager` + `ConnectivityManager` behavior. Verifies, at minimum: a download started with `allowMetered: false` on a connection where only metered is available reaches `blocked_metered` (not stuck silently as `"running"`); `forceResume` on it produces a new `downloadId`, restarts from 0 bytes, and completes; persisted metadata survives an app process kill (simulated via the emulator's force-stop, matching this suite's existing device-lifecycle pattern) — start a download, force-stop the app, relaunch, confirm `forceResume` still works against the reattached download. Toggling the emulator's actual network type (metered vs unmetered) is the one piece that may need a documented manual/adb step (`adb shell svc wifi disable` / cellular data toggling) rather than a fully automated Playwright-style assertion — call this out explicitly in the implementation plan rather than silently skipping it.

## Migration note

This is a straight replacement of the force-cellular feature shipped in PR #100 (merged to `main`), not an additive change — the old `PAUSED_QUEUED_FOR_WIFI`-gated code path, the `allowMetered` field on `EntryRuntimeState`, and `handleForceCellular` are all removed as part of this work, not kept alongside the new path.
