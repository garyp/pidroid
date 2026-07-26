/**
 * Settings "Local model" section — download, verify, delete, and monitor
 * on-device LiteRT-LM models from `LOCAL_MODEL_CATALOG` (Task 6).
 *
 * All logic lives in this one component (per the brief: "no new abstraction
 * layers") and talks directly to the two guest-js plugins:
 *   - `@pidroid/plugin-file-downloader` (start/watch/list/cancel/remove +
 *     sha256 + downloads root)
 *   - `@pidroid/plugin-local-llm` (`status()` only — this section never
 *     loads/generates, that's the worker-side `pidroid-local` provider's job,
 *     see `src/extensions-default/local-model-provider.ts`)
 * plus `src/lib/auth.ts`'s Stronghold-backed `setCredential`/`getCredential`/
 * `removeCredential` for the Hugging Face token (provider id `"huggingface"`
 * — a download-time credential, NOT an LLM-provider API key; see that
 * module's doc comment for why the two are deliberately kept separate).
 *
 * Platform guard: both plugins are Android-only for real work (desktop
 * Rust stubs return `UNSUPPORTED_PLATFORM: ...`, see `desktop.rs` in each
 * plugin crate) except `local-llm|status` and `file-downloader|get_downloads_root`/
 * `sha256`, which the desktop stubs implement for real. `listDownloads()` is
 * called unconditionally on mount anyway (to re-attach in-flight downloads),
 * so it doubles as the platform probe: if it rejects at all — expected case
 * is the desktop stub's `UNSUPPORTED_PLATFORM: ...` message, but any other
 * rejection is treated identically — the section renders a single "Android
 * only" notice (with the raw error message for diagnosis) instead of the
 * per-model rows, and never calls any other plugin command that would also
 * fail. No `platform_info`-style helper exists elsewhere in the codebase to
 * reuse (checked), so this is the section's own minimal probe rather than a
 * new shared abstraction.
 */
import { useEffect, useState } from "react";
import {
  startDownload,
  watchDownload,
  listDownloads,
  cancelDownload,
  removeDownload,
  sha256,
  getDownloadsRoot,
  type DownloadEntry,
  type DownloadEvent,
} from "@pidroid/plugin-file-downloader";
import { status as getLocalLlmStatus } from "@pidroid/plugin-local-llm";
import { LOCAL_MODEL_CATALOG, isPinned, modelRelativePath, type LocalModelEntry } from "../local-llm/catalog";
import { getCredential, setCredential, removeCredential } from "../lib/auth";

/** Hugging Face token is stored under this Stronghold provider slot — a
 * download-time credential (Authorization header for gated repos), not an
 * LLM-provider API key. See the module doc comment above. */
const HF_CREDENTIAL_PROVIDER = "huggingface";

type LocalLlmStatus = Awaited<ReturnType<typeof getLocalLlmStatus>>;

/** Narrowed catalog entry with all network-derived fields guaranteed
 * non-null — the same shape `isPinned` narrows to. Named locally for
 * readability at call sites below. */
type PinnedModelEntry = LocalModelEntry & {
  pinned: true;
  url: string;
  fileName: string;
  sizeBytes: number;
  sha256: string;
};

/** Per-entry runtime state driving the UI. Not persisted (except the
 * "verified" flag, see `readVerifiedAbsolutePath`/`writeVerifiedFlag` below)
 * — rebuilt on every mount from `listDownloads()` + localStorage. `notice` is
 * carried on every variant (not just "idle") so a transient error (e.g. a
 * failed Delete) can be shown without discarding the state it happened in. */
type EntryRuntimeState =
  | { status: "idle"; notice?: string }
  | { status: "downloading"; downloadId: number; bytesDownloaded: number; totalBytes: number; notice?: string }
  | { status: "verifying"; downloadId: number; notice?: string }
  | { status: "ready"; downloadId: number; absolutePath: string; notice?: string };

const IDLE_STATE: EntryRuntimeState = { status: "idle" };

/** Placeholder downloadId used for the brief instant between "Download"
 * being clicked and `startDownload`'s promise resolving with the real id. A
 * wire `DownloadEvent` can legitimately arrive first (it carries its own
 * real `downloadId`), in which case the resolved-promise handler must NOT
 * clobber that already-more-current state — see `handleDownload`. */
const PENDING_DOWNLOAD_ID = -1;

/** Composes the absolute path a catalog entry's file lives/will live at,
 * duplicating `joinDownloadsPath` from `src/extensions-default/local-model-provider.ts`
 * (a one-line pure function, not exported there) — same
 * intentional-duplication rationale that file's own doc comment gives for
 * hand-rolling the plugin command shapes: this is UI code with no reason to
 * import from the worker-only provider module. */
function joinDownloadsPath(downloadsRoot: string, relativePath: string): string {
  return `${downloadsRoot.replace(/\/+$/, "")}/${relativePath}`;
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "unknown size";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unitIndex = 0;
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024;
    unitIndex++;
  }
  return `${value.toFixed(unitIndex === 0 ? 0 : 1)} ${units[unitIndex]}`;
}

function verifiedStorageKey(entry: { id: string; sha256: string }): string {
  return `pidroid:localModel:verified:${entry.id}:${entry.sha256}`;
}

/** Reads the "this file was hashed once and matched" flag written by
 * `verifyDownloadedFile` below. Keyed by entry id + sha256 so a catalog
 * update (new sha256 for the same id) invalidates any stale flag
 * automatically — the old key simply stops being read. */
function readVerifiedAbsolutePath(entry: { id: string; sha256: string }): string | null {
  try {
    const raw = localStorage.getItem(verifiedStorageKey(entry));
    if (!raw) return null;
    const parsed: unknown = JSON.parse(raw);
    if (parsed && typeof parsed === "object" && typeof (parsed as { absolutePath?: unknown }).absolutePath === "string") {
      return (parsed as { absolutePath: string }).absolutePath;
    }
    return null;
  } catch {
    return null;
  }
}

function writeVerifiedFlag(entry: { id: string; sha256: string }, absolutePath: string): void {
  try {
    localStorage.setItem(verifiedStorageKey(entry), JSON.stringify({ absolutePath }));
  } catch {
    // Best-effort — localStorage may be unavailable/full; a missing flag
    // just means the next mount re-hashes once instead of skipping it.
  }
}

function clearVerifiedFlag(entry: { id: string; sha256: string }): void {
  try {
    localStorage.removeItem(verifiedStorageKey(entry));
  } catch {
    // Best-effort, see writeVerifiedFlag.
  }
}

/**
 * Fix round 1 (CRITICAL, coordinator review): the Kotlin downloader
 * (`DownloaderPlugin.kt`'s `cursorToEntry`) only populates `absolutePath` on
 * a `listDownloads()` row when `status == "complete"` — the wire type is
 * `Option<String>`, always `None` for `running`/`paused`/`failed` rows. That
 * means the boot-time reconstruction can NEVER correlate an in-flight or
 * failed download back to its catalog entry by `absolutePath` alone (the
 * running/paused/failed branches that used to try that were dead code: no
 * row ever matches). The fix is this persisted `entry.id -> downloadId`
 * mapping, written once `startDownload()` resolves with a real id and read
 * back on mount — `listDownloads()` rows always carry `downloadId`
 * regardless of status, so looking a row up BY id (not by path) works for
 * every status. Cleared whenever a download reaches a terminal state
 * (complete, failed-after-notice-shown, cancelled, deleted) so a finished
 * download doesn't keep re-triggering the reattach path forever.
 */
function activeDownloadStorageKey(entryId: string): string {
  return `pidroid:localModel:activeDownload:${entryId}`;
}

function readActiveDownloadId(entryId: string): number | null {
  try {
    const raw = localStorage.getItem(activeDownloadStorageKey(entryId));
    if (!raw) return null;
    const parsed = Number(raw);
    return Number.isFinite(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

function writeActiveDownloadId(entryId: string, downloadId: number): void {
  try {
    localStorage.setItem(activeDownloadStorageKey(entryId), String(downloadId));
  } catch {
    // Best-effort — a missing mapping just means a future mount can't
    // reattach this in-flight download; the row will look idle until the
    // user retries. No worse than the pre-fix behavior for every entry.
  }
}

function clearActiveDownloadId(entryId: string): void {
  try {
    localStorage.removeItem(activeDownloadStorageKey(entryId));
  } catch {
    // Best-effort, see writeActiveDownloadId.
  }
}

export function LocalModelSection() {
  /** null = probing, false = confirmed unsupported (desktop), true = confirmed Android. */
  const [platformSupported, setPlatformSupported] = useState<boolean | null>(null);
  const [platformError, setPlatformError] = useState<string>("");
  const [downloadsRoot, setDownloadsRoot] = useState<string>("");
  const [entryStates, setEntryStates] = useState<Record<string, EntryRuntimeState>>({});
  const [llmStatus, setLlmStatus] = useState<LocalLlmStatus | null>(null);

  // ── Hugging Face token (gated-download credential) ────────────────────────
  const showHfTokenRow = LOCAL_MODEL_CATALOG.some((entry) => entry.requiresHfToken);
  /** In-memory only — never re-rendered into the input; used solely to build
   * the Authorization header for a gated download. */
  const [hfToken, setHfToken] = useState<string | null>(null);
  const [hfTokenSaved, setHfTokenSaved] = useState<boolean>(false);
  const [hfTokenInput, setHfTokenInput] = useState<string>("");
  const [hfTokenStatus, setHfTokenStatus] = useState<string>("");

  /**
   * Verifies a just-completed download's sha256 against the catalog, once.
   * On match: persists the verified flag and flips the entry to "ready". On
   * mismatch: deletes the corrupt file via `removeDownload` and reverts to
   * "idle" with a retry notice — never leaves a corrupt file registered as
   * ready.
   */
  async function verifyDownloadedFile(entry: PinnedModelEntry, downloadId: number, absolutePath: string): Promise<void> {
    try {
      const { hex } = await sha256(absolutePath);
      if (hex.toLowerCase() === entry.sha256.toLowerCase()) {
        writeVerifiedFlag(entry, absolutePath);
        setEntryStates((prev) => ({ ...prev, [entry.id]: { status: "ready", downloadId, absolutePath } }));
      } else {
        clearVerifiedFlag(entry);
        try {
          await removeDownload(downloadId);
        } catch {
          // Best-effort cleanup — still revert the UI state below either way.
        }
        setEntryStates((prev) => ({ ...prev, [entry.id]: { status: "idle", notice: "Corrupt download, retry" } }));
      }
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [entry.id]: { status: "idle", notice: `Verification failed: ${err instanceof Error ? err.message : String(err)}` },
      }));
    }
  }

  /** Shared handler for both `startDownload`'s onEvent callback and a
   * re-attached `watchDownload`'s onEvent callback — same wire shape either
   * way (`DownloadEvent`). */
  function handleDownloadEvent(entry: PinnedModelEntry, event: DownloadEvent): void {
    if (event.status === "running" || event.status === "paused") {
      setEntryStates((prev) => ({
        ...prev,
        [entry.id]: {
          status: "downloading",
          downloadId: event.downloadId,
          bytesDownloaded: event.bytesDownloaded,
          totalBytes: event.totalBytes,
        },
      }));
    } else if (event.status === "complete") {
      // Terminal from the DownloadManager's perspective — clear the
      // reattach mapping regardless of what the sha256 check below finds;
      // any further JS-side verification bookkeeping is not a "download
      // in flight" anymore.
      clearActiveDownloadId(entry.id);
      if (!event.absolutePath) {
        setEntryStates((prev) => ({
          ...prev,
          [entry.id]: { status: "idle", notice: "Download completed without a file path" },
        }));
        return;
      }
      setEntryStates((prev) => ({ ...prev, [entry.id]: { status: "verifying", downloadId: event.downloadId } }));
      void verifyDownloadedFile(entry, event.downloadId, event.absolutePath);
    } else if (event.status === "failed") {
      // Terminal — clear the mapping once the failure notice is shown so a
      // future mount doesn't try to reattach a dead download; retrying
      // means clicking Download again, which writes a fresh mapping.
      clearActiveDownloadId(entry.id);
      setEntryStates((prev) => ({
        ...prev,
        [entry.id]: { status: "idle", notice: event.reason ? `Download failed: ${event.reason}` : "Download failed" },
      }));
    }
  }

  /** Resolves the ready/verifying state for a `listDownloads()` row whose
   * status is "complete" — shared by both reconstruction paths in `boot()`
   * below (the persisted-mapping lookup and the absolutePath-based fallback
   * for entries with no persisted mapping). Kicks off a one-time sha256
   * check when the row hasn't been verified in a previous session yet. */
  function resolveCompletedState(entry: PinnedModelEntry, downloadId: number, absolutePath: string): EntryRuntimeState {
    const verifiedPath = readVerifiedAbsolutePath(entry);
    if (verifiedPath === absolutePath) {
      return { status: "ready", downloadId, absolutePath };
    }
    void verifyDownloadedFile(entry, downloadId, absolutePath);
    return { status: "verifying", downloadId };
  }

  useEffect(() => {
    let cancelled = false;

    async function boot(): Promise<void> {
      // listDownloads() doubles as the platform probe (see doc comment at
      // top of file) — it's needed unconditionally anyway to re-attach any
      // in-flight downloads that survived an app restart.
      let downloads: DownloadEntry[];
      try {
        downloads = await listDownloads();
      } catch (err) {
        if (cancelled) return;
        const message = err instanceof Error ? err.message : String(err);
        // Any listDownloads() rejection renders the same graceful
        // "unsupported" state — the expected case is the desktop stub's
        // UNSUPPORTED_PLATFORM message, but a real (unexpected) Android
        // failure gets the identical safe fallback rather than an uncaught
        // rejection, per the "fail gracefully into visible error text"
        // requirement.
        setPlatformSupported(false);
        setPlatformError(message);
        return;
      }
      if (cancelled) return;
      setPlatformSupported(true);

      let root = "";
      try {
        const res = await getDownloadsRoot();
        root = res.path;
        setDownloadsRoot(root);
      } catch {
        // Shouldn't happen once listDownloads() succeeded, but degrade
        // gracefully — matching/active-badge logic below just finds nothing.
      }
      if (cancelled) return;

      const nextStates: Record<string, EntryRuntimeState> = {};
      for (const entry of LOCAL_MODEL_CATALOG) {
        if (!isPinned(entry)) continue;

        // Primary path: look up this entry's persisted downloadId (fix
        // round 1 — see activeDownloadStorageKey's doc comment). Rows from
        // listDownloads() always carry downloadId regardless of status, so
        // this is the only reliable way to reattach a running/paused/failed
        // download — absolutePath is only ever populated by the Kotlin side
        // once status is "complete".
        const activeId = readActiveDownloadId(entry.id);
        if (activeId !== null) {
          const row = downloads.find((d) => d.downloadId === activeId);
          if (!row) {
            // The id no longer resolves to any row (removed elsewhere,
            // stale mapping) — drop it and fall through to the
            // absolutePath-based fallback below.
            clearActiveDownloadId(entry.id);
          } else if (row.status === "running" || row.status === "paused") {
            nextStates[entry.id] = {
              status: "downloading",
              downloadId: row.downloadId,
              bytesDownloaded: row.bytesDownloaded,
              totalBytes: row.totalBytes,
            };
            watchDownload(row.downloadId, (event) => {
              // Guard against a StrictMode double-invoked effect (or a real
              // unmount) resolving after this run was torn down — without
              // this, a stale reattach could setState on a superseded/gone
              // component instance.
              if (cancelled) return;
              handleDownloadEvent(entry, event);
            }).catch(() => {
              // Best-effort re-attach — if it fails the row just stays at
              // the last-known progress from listDownloads() until a
              // manual retry.
            });
            continue;
          } else if (row.status === "failed") {
            clearActiveDownloadId(entry.id);
            nextStates[entry.id] = { status: "idle", notice: "Download failed" };
            continue;
          } else if (row.status === "complete" && row.absolutePath) {
            clearActiveDownloadId(entry.id);
            nextStates[entry.id] = resolveCompletedState(entry, row.downloadId, row.absolutePath);
            continue;
          }
        }

        // Fallback: no persisted mapping (or it just resolved to nothing) —
        // reconcile a READY/verifying state via absolutePath, which is the
        // only field Kotlin populates for a "complete" row. This is what
        // lets a download that completed in a previous session (mapping
        // long since cleared) still show up as ready/verifying on a fresh
        // mount.
        if (!nextStates[entry.id]) {
          const expectedPath = root ? joinDownloadsPath(root, modelRelativePath(entry)) : null;
          const match = expectedPath
            ? downloads.find((d) => d.status === "complete" && d.absolutePath === expectedPath)
            : undefined;
          if (match && match.absolutePath) {
            nextStates[entry.id] = resolveCompletedState(entry, match.downloadId, match.absolutePath);
          }
        }
      }
      if (!cancelled && Object.keys(nextStates).length > 0) {
        setEntryStates((prev) => ({ ...prev, ...nextStates }));
      }

      try {
        const st = await getLocalLlmStatus();
        if (!cancelled) setLlmStatus(st);
      } catch {
        // Badge just won't show — see doc comment: local-llm|status is real
        // on desktop too, so this should only fail on a genuine Android error.
      }
    }

    void boot();

    if (showHfTokenRow) {
      getCredential(HF_CREDENTIAL_PROVIDER)
        .then((token) => {
          if (cancelled) return;
          if (token) {
            setHfToken(token);
            setHfTokenSaved(true);
          }
        })
        .catch(() => {
          // Vault unavailable — treat as "no token saved".
        });
    }

    return () => {
      cancelled = true;
    };
    // Intentionally runs once on mount only: `showHfTokenRow` is derived from
    // the static catalog (never changes at runtime) and the plugin functions
    // are stable module-level imports, so there is nothing meaningful to
    // re-run this effect on.
  }, []);

  async function handleDownload(entry: PinnedModelEntry): Promise<void> {
    if (entry.requiresHfToken && !hfToken) return;
    setEntryStates((prev) => ({
      ...prev,
      [entry.id]: { status: "downloading", downloadId: PENDING_DOWNLOAD_ID, bytesDownloaded: 0, totalBytes: entry.sizeBytes },
    }));
    try {
      const headers = entry.requiresHfToken && hfToken ? { Authorization: `Bearer ${hfToken}` } : undefined;
      const { downloadId } = await startDownload(
        { url: entry.url, relativePath: modelRelativePath(entry), headers, allowMetered: false },
        (event) => handleDownloadEvent(entry, event),
      );
      // Persist the reattach mapping now that a real downloadId exists —
      // fix round 1 (CRITICAL): this is what makes a later mount able to
      // find this download by id (listDownloads() rows carry downloadId
      // regardless of status, unlike absolutePath which Kotlin only fills
      // in once complete). Cleared on any terminal event — see
      // handleDownloadEvent/handleCancel/handleDelete.
      writeActiveDownloadId(entry.id, downloadId);
      // Only fill in the real downloadId if no wire event has already
      // replaced the placeholder state with authoritative progress — never
      // regress bytesDownloaded back to 0 if one has.
      setEntryStates((prev) => {
        const cur = prev[entry.id];
        if (cur && cur.status === "downloading" && cur.downloadId === PENDING_DOWNLOAD_ID) {
          return { ...prev, [entry.id]: { ...cur, downloadId } };
        }
        return prev;
      });
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [entry.id]: { status: "idle", notice: `Failed to start download: ${err instanceof Error ? err.message : String(err)}` },
      }));
    }
  }

  async function handleCancel(entry: PinnedModelEntry): Promise<void> {
    const current = entryStates[entry.id];
    if (!current || current.status !== "downloading" || current.downloadId === PENDING_DOWNLOAD_ID) return;
    try {
      await cancelDownload(current.downloadId);
    } catch (err) {
      // Fix round 1 (IMPORTANT): a failed native cancel must NOT be
      // silently treated as success — the download is presumably still
      // running. Stay in "downloading" (keep the mapping so a remount can
      // still reattach) and surface the failure so the user can retry the
      // cancel, consistent with every other fallible call path here.
      setEntryStates((prev) => ({
        ...prev,
        [entry.id]: { ...current, notice: `Cancel failed: ${err instanceof Error ? err.message : String(err)}` },
      }));
      return;
    }
    clearActiveDownloadId(entry.id);
    setEntryStates((prev) => ({ ...prev, [entry.id]: IDLE_STATE }));
  }

  async function handleDelete(entry: PinnedModelEntry): Promise<void> {
    const current = entryStates[entry.id];
    if (!current || current.status !== "ready") return;
    try {
      await removeDownload(current.downloadId);
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [entry.id]: {
          status: "ready",
          downloadId: current.downloadId,
          absolutePath: current.absolutePath,
          notice: `Delete failed: ${err instanceof Error ? err.message : String(err)}`,
        },
      }));
      return;
    }
    clearVerifiedFlag(entry);
    // Defensive — the mapping should already be gone by the time an entry
    // reaches "ready" (cleared on the "complete" event/row), but clear it
    // unconditionally so a stale mapping can never resurrect a deleted
    // download on a future mount.
    clearActiveDownloadId(entry.id);
    setEntryStates((prev) => ({ ...prev, [entry.id]: IDLE_STATE }));
  }

  async function handleSaveHfToken(): Promise<void> {
    const trimmed = hfTokenInput.trim();
    if (!trimmed) return;
    setHfTokenStatus("Saving…");
    try {
      await setCredential(HF_CREDENTIAL_PROVIDER, trimmed);
      setHfToken(trimmed);
      setHfTokenSaved(true);
      setHfTokenInput("");
      setHfTokenStatus("Saved.");
    } catch (err) {
      setHfTokenStatus(`Failed to save: ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  async function handleClearHfToken(): Promise<void> {
    setHfTokenStatus("Clearing…");
    try {
      await removeCredential(HF_CREDENTIAL_PROVIDER);
      setHfToken(null);
      setHfTokenSaved(false);
      setHfTokenStatus("Cleared.");
    } catch (err) {
      setHfTokenStatus(`Failed to clear: ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  if (platformSupported === null) {
    return <p className="settings-hint">Checking local model support…</p>;
  }

  if (platformSupported === false) {
    return (
      <p className="settings-hint" data-testid="local-model-platform-unsupported">
        On-device models require Android.
        {platformError ? ` (${platformError})` : ""}
      </p>
    );
  }

  return (
    <>
      {showHfTokenRow && (
        <div className="settings-row">
          <label htmlFor="local-model-hf-token">Hugging Face token</label>
          <input
            id="local-model-hf-token"
            type="password"
            data-testid="local-model-hf-token-input"
            placeholder={hfTokenSaved ? "Token set — leave blank to keep" : "hf_…"}
            value={hfTokenInput}
            onChange={(e) => setHfTokenInput(e.target.value)}
          />
          <button type="button" data-testid="local-model-hf-token-save" onClick={() => void handleSaveHfToken()}>
            Save
          </button>
          {hfTokenSaved && (
            <button type="button" data-testid="local-model-hf-token-clear" onClick={() => void handleClearHfToken()}>
              Clear
            </button>
          )}
        </div>
      )}
      {showHfTokenRow && hfTokenStatus && <p className="settings-hint">{hfTokenStatus}</p>}

      {LOCAL_MODEL_CATALOG.map((entry) => {
        if (!isPinned(entry)) {
          return (
            <div className="settings-row" key={entry.id} data-testid={`local-model-row-${entry.id}`}>
              <label>{entry.name}</label>
              <span className="settings-hint">Not yet available (catalog entry not pinned)</span>
            </div>
          );
        }

        const state = entryStates[entry.id] ?? IDLE_STATE;
        const expectedPath = downloadsRoot ? joinDownloadsPath(downloadsRoot, modelRelativePath(entry)) : null;
        const isActive =
          state.status === "ready" && llmStatus?.loaded === true && expectedPath !== null && llmStatus?.modelPath === expectedPath;
        const hfTokenMissing = entry.requiresHfToken && !hfToken;

        return (
          <div className="settings-row" key={entry.id} data-testid={`local-model-row-${entry.id}`}>
            <label>{entry.name}</label>

            {state.status === "idle" && (
              <>
                <button
                  type="button"
                  data-testid={`local-model-download-${entry.id}`}
                  disabled={hfTokenMissing}
                  title={hfTokenMissing ? "Hugging Face token required" : undefined}
                  onClick={() => void handleDownload(entry)}
                >
                  Download
                </button>
                <span className="settings-hint">
                  {formatBytes(entry.sizeBytes)} — requires Wi-Fi/unmetered network
                  {hfTokenMissing ? " · Hugging Face token required" : ""}
                </span>
              </>
            )}

            {state.status === "downloading" && (
              <>
                <progress
                  data-testid={`local-model-progress-${entry.id}`}
                  value={state.bytesDownloaded}
                  max={state.totalBytes || 1}
                />
                <span className="settings-hint">
                  {formatBytes(state.bytesDownloaded)} / {formatBytes(state.totalBytes)}
                </span>
                {state.downloadId !== PENDING_DOWNLOAD_ID && (
                  <button type="button" data-testid={`local-model-cancel-${entry.id}`} onClick={() => void handleCancel(entry)}>
                    Cancel
                  </button>
                )}
              </>
            )}

            {state.status === "verifying" && <span className="settings-hint">Verifying…</span>}

            {state.status === "ready" && (
              <>
                <button type="button" data-testid={`local-model-delete-${entry.id}`} onClick={() => void handleDelete(entry)}>
                  Delete
                </button>
                {isActive && llmStatus?.activeBackend && (
                  <span className="settings-hint" data-testid={`local-model-badge-${entry.id}`}>
                    Active backend: {llmStatus.activeBackend}
                    {llmStatus.supportsSpeculativeDecoding ? " · MTP" : ""}
                  </span>
                )}
              </>
            )}

            {state.notice && (
              <span className="settings-hint" data-testid={`local-model-notice-${entry.id}`}>
                {state.notice}
              </span>
            )}
          </div>
        );
      })}
    </>
  );
}

export default LocalModelSection;
