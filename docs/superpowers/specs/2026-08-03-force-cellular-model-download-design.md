# Force a model download over cellular data, per download

## Context

`LocalModelSection.tsx`'s `startEntryDownload` always calls
`startDownload({ ..., allowMetered: false, ... })` — a literal, not a variable
(`src/ui/LocalModelSection.tsx:966`). Android's `DownloadManager` (wired up in
`DownloaderPlugin.kt:200`, `.setAllowedOverMetered(args.allowMetered ?: false)`)
then refuses to run the download at all while only a metered (cellular/hotspot)
connection is available — it enqueues the request in `STATUS_PAUSED` with
reason `PAUSED_QUEUED_FOR_WIFI` and waits for Wi-Fi, indefinitely.

That's the right default (avoid silently burning a user's data plan on a
multi-hundred-MB model), but there's currently no way to override it — not even
when the user is fully aware they're off Wi-Fi and is fine spending the data.
The plugin already threads an optional `allowMetered` boolean end-to-end
(guest-js → Rust `StartDownloadRequest` → mobile bridge → Kotlin), so the wire
supports this; only the UI is missing.

`DownloaderPlugin.kt`'s poller already surfaces the pause reason on every wire
`DownloadEvent` (`reason: String?`, `reasonToString()` mapping
`PAUSED_QUEUED_FOR_WIFI` etc.), but `LocalModelSection.tsx` currently discards
it: a `"paused"` event is folded into the same `"downloading"` UI state as
`"running"`, with no reason kept anywhere in `EntryRuntimeState`.

## Goal

Let the user force a specific stuck-on-Wi-Fi download to proceed over cellular
data, on a per-download basis, without changing the safe-by-default behavior
for every other download.

## Non-goals

- A proactive "allow cellular" checkbox/setting shown before every download
  starts. Decided against in brainstorming: the override should only appear
  once a download is actually blocked, not clutter every row.
- A global "always allow cellular" preference. Out of scope; can be a future
  spec if requested.
- Any new Rust/Kotlin work. The `allowMetered` plumbing already exists end to
  end; this is a UI-only change plus surfacing data (`reason`) the plugin
  already emits.

## Design

### 1. Track the pause reason — `EntryRuntimeState`

Add an optional field to the `"downloading"` variant:

```ts
| { status: "downloading"; downloadId: number; bytesDownloaded: number; totalBytes: number; reason?: string; notice?: string }
```

### 2. Populate it — `handleDownloadEvent`

Currently (`LocalModelSection.tsx:646`):

```ts
if (event.status === "running" || event.status === "paused") {
  setEntryStates((prev) => ({
    ...prev,
    [key]: { status: "downloading", downloadId: event.downloadId, bytesDownloaded: event.bytesDownloaded, totalBytes: event.totalBytes },
  }));
}
```

Change to also carry `reason: event.reason` (which is `undefined` on a
`"running"` event, since `DownloaderPlugin.kt` only populates `COLUMN_REASON`
for `"failed"`/`"paused"` rows — see lines 379-385). This means the reason
clears itself automatically the moment the download resumes (e.g. Wi-Fi comes
back before the user does anything), with no extra logic needed.

Same change applies to the boot-time reattach path (the `watchDownload`
callback in the mount effect, ~line 777-785), which calls the same
`handleDownloadEvent` — no separate change needed there since it's shared
plumbing.

### 3. Thread `allowMetered` through the start path — `startEntryDownload`

Add a 4th parameter, defaulting to `false`, and pass it through instead of the
hardcoded literal:

```ts
async function startEntryDownload(
  entry: PinnedModelEntry,
  preferred: ResolvedArtifact,
  previousReadyState?: Extract<EntryRuntimeState, { status: "ready" }>,
  allowMetered: boolean = false,
): Promise<void> {
  ...
  const { downloadId } = await startDownload(
    { ..., allowMetered, ... },
    ...
  );
```

`redownloadEntry`'s existing call site is unaffected (keeps the implicit
`false` default).

### 4. New action — `handleForceCellular`

A new handler, mirroring `handleCancel`'s shape and error handling
(`LocalModelSection.tsx:1095-1112`):

```ts
async function handleForceCellular(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
  const key = slotKey(entry.id, preferred.soc);
  const current = entryStates[key];
  if (!current || current.status !== "downloading" || current.downloadId === PENDING_DOWNLOAD_ID) return;
  try {
    await cancelDownload(current.downloadId);
  } catch (err) {
    setEntryStates((prev) => ({ ...prev, [key]: { ...current, notice: `Couldn't switch to cellular: ${err instanceof Error ? err.message : String(err)}` } }));
    return;
  }
  clearActiveDownloadId(entry.id, preferred.soc);
  await startEntryDownload(entry, preferred, undefined, true);
}
```

`DownloadManager` has no API to change an existing request's network
constraint, so the only way to "allow metered" for an already-enqueued,
paused-for-Wi-Fi request is to cancel it and re-enqueue the same slot with
`allowMetered: true`. This is safe here specifically because the request is
still paused (0 bytes committed past whatever `DownloadManager` itself may
have buffered) — same reasoning `redownloadEntry`'s doc comment already
establishes for why a fresh `startEntryDownload` call is the right primitive
for restarting a slot.

A cancel failure keeps the row in its current `"downloading"` state with a
notice (does not silently drop to idle or attempt the restart against a
possibly-still-live download) — same failure posture as `handleCancel`.

### 5. UI — the render branch for `state.status === "downloading"`

When `state.reason === "PAUSED_QUEUED_FOR_WIFI"`, add a hint and a button next
to the existing Cancel button:

```tsx
{state.reason === "PAUSED_QUEUED_FOR_WIFI" && (
  <>
    <span className="settings-hint">Waiting for Wi-Fi</span>
    <button
      type="button"
      data-testid={`local-model-force-cellular-${testIdSuffix}`}
      onClick={() => void handleForceCellular(entry, slot)}
    >
      Download over cellular data anyway
    </button>
  </>
)}
```

Placed alongside the existing progress bar and Cancel button, not replacing
them — the user can still Cancel outright instead.

Other pause reasons (`PAUSED_WAITING_FOR_NETWORK`, `PAUSED_WAITING_TO_RETRY`,
`PAUSED_UNKNOWN`) don't get this button — forcing `allowMetered: true` doesn't
help a download that's paused for a reason unrelated to the metered
restriction (no network at all, a transient retry backoff, etc.), so showing
it only for the one reason it actually fixes avoids a misleading affordance.

## Testing

1. **Unit** (`tests/`): `handleDownloadEvent`-equivalent coverage (or a
   dedicated small unit test of the state-reducer logic if it's more naturally
   isolated) asserting a `"paused"` event with
   `reason: "PAUSED_QUEUED_FOR_WIFI"` produces `entryStates[key].reason ===
   "PAUSED_QUEUED_FOR_WIFI"`, and a subsequent `"running"` event clears it.
2. **Playwright E2E** (`tests/e2e/`): drive the mocked download channel
   (`tests/e2e/fixtures/tauri-mock.ts`) to emit a paused/`PAUSED_QUEUED_FOR_WIFI`
   event for a download in progress; assert the "Download over cellular data
   anyway" button appears; click it; assert the mock records a `cancel_download`
   call for the old id followed by a `start_download` call with
   `allowMetered: true`.
3. **Android**: not required. No Kotlin/Rust changes — the plugin already
   emits `reason` and already honors `allowMetered`; this spec only consumes
   both from existing TS-side render/state code covered by the layers above.

## Amendment (post-review)

The whole-branch review found the original §4 claim — "safe here specifically
because the request is still paused (0 bytes committed...)" — was wrong:
`PAUSED_QUEUED_FOR_WIFI` fires on any resume attempt, not just at enqueue
time, so a download that drops from Wi-Fi to cellular mid-transfer can be
paused with the same reason well past 0 bytes, and the cancel-then-restart
does discard that progress. The render now warns when `bytesDownloaded > 0`
before the user clicks the override.

Also added: an `allowMetered` field on the `"downloading"` state, so a
download that was already restarted with `allowMetered: true` and still
gets paused for the same reason (a device/carrier data cap,
`DownloadManager.getMaxBytesOverMobile()`) shows a terminal "won't allow
this download over cellular" message instead of re-offering the same
override forever.
