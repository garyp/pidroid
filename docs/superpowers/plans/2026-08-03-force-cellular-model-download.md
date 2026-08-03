# Force-Cellular Model Download Override Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let the user force a specific local-model download that's stuck waiting for Wi-Fi to proceed over cellular data instead, without changing the safe-by-default (Wi-Fi-only) behavior for every other download.

**Architecture:** `LocalModelSection.tsx`'s `EntryRuntimeState` gains an optional `reason` field on its `"downloading"` variant, populated straight from the `DownloadEvent.reason` the Kotlin plugin already emits (`PAUSED_QUEUED_FOR_WIFI` when metered-blocked). When that specific reason is present, the render shows a "Waiting for Wi-Fi" hint and a "Download over cellular data anyway" button. Clicking it cancels the paused download and re-enqueues the same slot via the existing `startEntryDownload`, now accepting an `allowMetered` parameter that's threaded straight into `startDownload()`. No Rust/Kotlin changes — the plugin already supports `allowMetered` end to end and already emits `reason`.

**Tech Stack:** TypeScript, React 19, Vitest (jsdom), Playwright E2E, Tauri 2.x invoke bridge (`@pidroid/plugin-file-downloader`).

## Global Constraints

- TS strict mode; `verbatimModuleSyntax`; `noUnusedLocals`/`noUnusedParameters` — no unused imports/params.
- Every changed file must pass `npm run build` (`tsc --noEmit && vite build`).
- Default suite `npm test` must stay green after every task.
- No dynamic `import()` inside function bodies.
- The one distinguishable pause reason this feature acts on is the literal substring `"PAUSED_QUEUED_FOR_WIFI"` (from `DownloaderPlugin.kt`'s `reasonToString()`) — other pause reasons (`PAUSED_WAITING_FOR_NETWORK`, `PAUSED_WAITING_TO_RETRY`, `PAUSED_UNKNOWN`) must NOT show the override, since forcing `allowMetered: true` doesn't fix them.
- Full design background: `docs/superpowers/specs/2026-08-03-force-cellular-model-download-design.md`.

---

### Task 1: State, handler, and render — `src/ui/LocalModelSection.tsx`

**Files:**
- Modify: `src/ui/LocalModelSection.tsx`
- Test: `tests/local-model-force-cellular.test.tsx` (new file)

**Interfaces:**
- Produces: `EntryRuntimeState`'s `"downloading"` variant gains `reason?: string`. `startEntryDownload(entry, preferred, previousReadyState?, allowMetered = false)` — new 4th parameter, consumed by Task 2's E2E test indirectly (via the UI, not imported directly). `handleForceCellular(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void>` — new function, wired to the new button's `onClick`.

- [ ] **Step 1: Write the failing unit test**

Create `tests/local-model-force-cellular.test.tsx`:

```tsx
// @vitest-environment jsdom
/**
 * Per-download force-cellular override: when a download is paused waiting
 * for Wi-Fi (DownloadManager's PAUSED_QUEUED_FOR_WIFI reason, surfaced by
 * DownloaderPlugin.kt on every DownloadEvent), the user can force it to
 * proceed over cellular data instead. See
 * docs/superpowers/specs/2026-08-03-force-cellular-model-download-design.md.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";
import { LocalModelSection } from "../src/ui/LocalModelSection";
import { LOCAL_MODEL_CATALOG, isPinned } from "../src/local-llm/catalog";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockRejectedValue(new Error("UNSUPPORTED_PLATFORM: test")),
  Channel: class {},
}));

let downloadEventHandler: ((event: Record<string, unknown>) => void) | undefined;
const startDownloadMock = vi.fn().mockImplementation((_opts: unknown, onEvent: (event: Record<string, unknown>) => void) => {
  downloadEventHandler = onEvent;
  return Promise.resolve({ downloadId: 1 });
});
const cancelDownloadMock = vi.fn().mockResolvedValue(undefined);

vi.mock("@pidroid/plugin-file-downloader", () => ({
  getDownloadsRoot: vi.fn().mockResolvedValue({ path: "/downloads" }),
  listDownloads: vi.fn().mockResolvedValue([]),
  startDownload: (...args: unknown[]) => startDownloadMock(...args),
  watchDownload: vi.fn(),
  cancelDownload: (...args: unknown[]) => cancelDownloadMock(...args),
  removeDownload: vi.fn().mockResolvedValue(undefined),
  sha256: vi.fn(),
}));

vi.mock("@pidroid/plugin-local-llm", () => ({
  status: vi.fn().mockResolvedValue({ loaded: false }),
  unloadModel: vi.fn().mockResolvedValue(undefined),
  getDeviceSoc: vi
    .fn()
    .mockResolvedValue({ socManufacturer: null, socModel: null, hardware: null, board: null }),
}));

vi.mock("../src/lib/auth", () => ({
  getCredential: vi.fn().mockResolvedValue(null),
  setCredential: vi.fn().mockResolvedValue(undefined),
  removeCredential: vi.fn().mockResolvedValue(undefined),
}));

beforeEach(() => {
  cleanup();
  localStorage.clear();
  startDownloadMock.mockClear();
  cancelDownloadMock.mockClear();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  downloadEventHandler = undefined;
});

const FIRST_PINNED = LOCAL_MODEL_CATALOG.find(isPinned)!;
const TEST_ID_SUFFIX = `${FIRST_PINNED.id}-portable`;

async function startDownloadAndGetHandler(): Promise<void> {
  render(<LocalModelSection />);
  const downloadBtn = await screen.findByTestId(`local-model-download-${TEST_ID_SUFFIX}`);
  fireEvent.click(downloadBtn);
  await waitFor(() => expect(downloadEventHandler).toBeDefined());
}

describe("LocalModelSection — force-cellular override", () => {
  it("shows a Wi-Fi-wait hint and override button when paused for PAUSED_QUEUED_FOR_WIFI", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({
      downloadId: 1,
      status: "paused",
      bytesDownloaded: 0,
      totalBytes: FIRST_PINNED.sizeBytes,
      reason: "PAUSED_QUEUED_FOR_WIFI",
    });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`)).toBeTruthy();
      expect(screen.getByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeTruthy();
    });
  });

  it("does not show the override for a non-Wi-Fi pause reason", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({
      downloadId: 1,
      status: "paused",
      bytesDownloaded: 0,
      totalBytes: FIRST_PINNED.sizeBytes,
      reason: "PAUSED_WAITING_FOR_NETWORK",
    });

    await waitFor(() => expect(screen.getByTestId(`local-model-progress-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("clears the hint once the download resumes running", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({
      downloadId: 1,
      status: "paused",
      bytesDownloaded: 0,
      totalBytes: FIRST_PINNED.sizeBytes,
      reason: "PAUSED_QUEUED_FOR_WIFI",
    });
    await waitFor(() => expect(screen.getByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeTruthy());

    downloadEventHandler!({
      downloadId: 1,
      status: "running",
      bytesDownloaded: 1000,
      totalBytes: FIRST_PINNED.sizeBytes,
    });

    await waitFor(() => expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull());
  });

  it("clicking the override cancels the paused download and restarts with allowMetered: true", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({
      downloadId: 1,
      status: "paused",
      bytesDownloaded: 0,
      totalBytes: FIRST_PINNED.sizeBytes,
      reason: "PAUSED_QUEUED_FOR_WIFI",
    });
    const overrideBtn = await screen.findByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`);

    fireEvent.click(overrideBtn);

    await waitFor(() => expect(startDownloadMock).toHaveBeenCalledTimes(2));
    expect(cancelDownloadMock).toHaveBeenCalledWith(1);
    const secondCallOpts = startDownloadMock.mock.calls[1][0] as { allowMetered?: boolean };
    expect(secondCallOpts.allowMetered).toBe(true);
  });
});
```

- [ ] **Step 2: Run the test to verify it fails**

Run: `npx vitest run tests/local-model-force-cellular.test.tsx -v`
Expected: FAIL — `local-model-wifi-wait-*`/`local-model-force-cellular-*` testids don't exist yet, and `startDownloadMock` is only called once (no `allowMetered` threading yet).

- [ ] **Step 3: Add the `reason` field and populate it in `handleDownloadEvent`**

In `src/ui/LocalModelSection.tsx`, change the `"downloading"` variant of `EntryRuntimeState` (around line 132):

```ts
// Before:
  | { status: "downloading"; downloadId: number; bytesDownloaded: number; totalBytes: number; notice?: string }
// After:
  | { status: "downloading"; downloadId: number; bytesDownloaded: number; totalBytes: number; reason?: string; notice?: string }
```

Then in `handleDownloadEvent` (around line 646), thread `event.reason` through — it's `undefined` on a `"running"` event and set on a `"paused"` one per `DownloaderPlugin.kt`'s `cursorToEntry`, so the hint clears itself the moment the download resumes:

```ts
// Before:
    if (event.status === "running" || event.status === "paused") {
      setEntryStates((prev) => ({
        ...prev,
        [key]: {
          status: "downloading",
          downloadId: event.downloadId,
          bytesDownloaded: event.bytesDownloaded,
          totalBytes: event.totalBytes,
        },
      }));
    } else if (event.status === "complete") {
// After:
    if (event.status === "running" || event.status === "paused") {
      setEntryStates((prev) => ({
        ...prev,
        [key]: {
          status: "downloading",
          downloadId: event.downloadId,
          bytesDownloaded: event.bytesDownloaded,
          totalBytes: event.totalBytes,
          reason: event.reason,
        },
      }));
    } else if (event.status === "complete") {
```

- [ ] **Step 4: Thread `allowMetered` through `startEntryDownload`**

Around line 949, add a 4th parameter and use it instead of the hardcoded literal:

```ts
// Before:
  async function startEntryDownload(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    previousReadyState?: Extract<EntryRuntimeState, { status: "ready" }>,
  ): Promise<void> {
// After:
  async function startEntryDownload(
    entry: PinnedModelEntry,
    preferred: ResolvedArtifact,
    previousReadyState?: Extract<EntryRuntimeState, { status: "ready" }>,
    allowMetered: boolean = false,
  ): Promise<void> {
```

And in the `startDownload` call inside it (around line 961-969):

```ts
// Before:
        {
          url: preferred.url,
          relativePath: modelRelativePath(entry, preferred.soc),
          headers,
          allowMetered: false,
          title: entry.name,
          description: "Downloading model…",
        },
// After:
        {
          url: preferred.url,
          relativePath: modelRelativePath(entry, preferred.soc),
          headers,
          allowMetered,
          title: entry.name,
          description: "Downloading model…",
        },
```

`redownloadEntry`'s existing call (`startEntryDownload(entry, preferred, current)`, 3 args) is unaffected — `allowMetered` defaults to `false`.

- [ ] **Step 5: Add `handleForceCellular`**

Immediately after `handleCancel` (around line 1112, right before `handleDelete`), add:

```ts
  /** Cancels a download currently paused waiting for Wi-Fi and immediately
   * restarts the same slot with `allowMetered: true`. DownloadManager has no
   * API to change an already-enqueued request's network constraint, so
   * cancel-then-restart is the only way to "allow metered" for a request
   * that's already paused — safe here specifically because the request is
   * still paused (no completed file to lose), same reasoning
   * `redownloadEntry`'s doc comment gives for using `startEntryDownload` as
   * the restart primitive. A cancel failure keeps the row in its current
   * "downloading" state with a notice — same failure posture as
   * `handleCancel` — rather than silently dropping to idle or attempting the
   * restart against a possibly-still-live download. */
  async function handleForceCellular(entry: PinnedModelEntry, preferred: ResolvedArtifact): Promise<void> {
    const key = slotKey(entry.id, preferred.soc);
    const current = entryStates[key];
    if (!current || current.status !== "downloading" || current.downloadId === PENDING_DOWNLOAD_ID) return;
    try {
      await cancelDownload(current.downloadId);
    } catch (err) {
      setEntryStates((prev) => ({
        ...prev,
        [key]: { ...current, notice: `Couldn't switch to cellular: ${err instanceof Error ? err.message : String(err)}` },
      }));
      return;
    }
    clearActiveDownloadId(entry.id, preferred.soc);
    await startEntryDownload(entry, preferred, undefined, true);
  }
```

- [ ] **Step 6: Render the hint and button**

In the `state.status === "downloading"` render branch (around line 1313-1325), add the new hint/button right after the existing progress bar span and before the Cancel button:

```tsx
// Before:
                  {state.status === "downloading" && (
                    <>
                      <progress data-testid={`local-model-progress-${testIdSuffix}`} value={state.bytesDownloaded} max={state.totalBytes || 1} />
                      <span className="settings-hint">
                        {formatBytes(state.bytesDownloaded)} / {formatBytes(state.totalBytes)}
                      </span>
                      {state.downloadId !== PENDING_DOWNLOAD_ID && (
                        <button type="button" data-testid={`local-model-cancel-${testIdSuffix}`} onClick={() => void handleCancel(entry, slot)}>
                          Cancel
                        </button>
                      )}
                    </>
                  )}
// After:
                  {state.status === "downloading" && (
                    <>
                      <progress data-testid={`local-model-progress-${testIdSuffix}`} value={state.bytesDownloaded} max={state.totalBytes || 1} />
                      <span className="settings-hint">
                        {formatBytes(state.bytesDownloaded)} / {formatBytes(state.totalBytes)}
                      </span>
                      {state.reason === "PAUSED_QUEUED_FOR_WIFI" && (
                        <>
                          <span className="settings-hint" data-testid={`local-model-wifi-wait-${testIdSuffix}`}>
                            Waiting for Wi-Fi
                          </span>
                          <button
                            type="button"
                            data-testid={`local-model-force-cellular-${testIdSuffix}`}
                            onClick={() => void handleForceCellular(entry, slot)}
                          >
                            Download over cellular data anyway
                          </button>
                        </>
                      )}
                      {state.downloadId !== PENDING_DOWNLOAD_ID && (
                        <button type="button" data-testid={`local-model-cancel-${testIdSuffix}`} onClick={() => void handleCancel(entry, slot)}>
                          Cancel
                        </button>
                      )}
                    </>
                  )}
```

- [ ] **Step 7: Run the test to verify it passes**

Run: `npx vitest run tests/local-model-force-cellular.test.tsx -v`
Expected: PASS (4 tests)

- [ ] **Step 8: Run the full default suite and type-check**

Run: `npm test && npx tsc --noEmit`
Expected: PASS, no type errors (this touches a shared component — confirm no other suite broke, e.g. `tests/local-model-section-ready-callback.test.tsx`, `tests/settings-view-local-model-picker.test.tsx`)

- [ ] **Step 9: Commit**

```bash
git add src/ui/LocalModelSection.tsx tests/local-model-force-cellular.test.tsx
git commit -m "feat(local-model): let a Wi-Fi-blocked download be forced over cellular"
```

---

### Task 2: E2E coverage — `tests/e2e/local-model-settings.spec.ts`

**Files:**
- Modify: `tests/e2e/local-model-settings.spec.ts`

**Interfaces:**
- Consumes: `openSettings(page)`, `startDownloadAndGetId(page, id)`, `emitEvent(page, downloadId, event)` (all already defined in this file), `window.__pidroidTauriCalls` (already-existing generic invoke-call recorder exposed by `tests/e2e/fixtures/tauri-mock.ts`, records every `{cmd, args}` — no new mock plumbing needed since `plugin:file-downloader|start_download`'s recorded `args` already includes `allowMetered` and `plugin:file-downloader|cancel_download`'s already includes `downloadId`).

- [ ] **Step 1: Write the failing E2E tests**

Add these two tests to `tests/e2e/local-model-settings.spec.ts`, right after the existing `"failed-cancel path: ..."` test (after line 315, before the `"token row: ..."` test):

```ts
  test("metered-blocked path: paused-for-Wi-Fi shows an override that restarts over cellular", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, {
      status: "paused",
      bytesDownloaded: 0,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
      reason: "PAUSED_QUEUED_FOR_WIFI",
    });

    await expect(page.getByTestId(`local-model-wifi-wait-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    const overrideBtn = page.getByTestId(`local-model-force-cellular-${QWEN_0_6B_ID}-portable`);
    await expect(overrideBtn).toBeVisible();

    await overrideBtn.click();

    // The old download is cancelled, a new one is started with allowMetered: true.
    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
    const calls = await page.evaluate(
      () => window.__pidroidTauriCalls as { cmd: string; args: Record<string, unknown> }[],
    );
    const cancelCalls = calls.filter((c) => c.cmd === "plugin:file-downloader|cancel_download");
    expect(cancelCalls.some((c) => c.args.downloadId === downloadId)).toBe(true);
    const startCalls = calls.filter((c) => c.cmd === "plugin:file-downloader|start_download");
    expect(startCalls.at(-1)!.args.allowMetered).toBe(true);
    // The hint is gone once the new (unblocked-by-default) download is running.
    await expect(page.getByTestId(`local-model-wifi-wait-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });

  test("a non-Wi-Fi pause reason does not show the cellular override", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, {
      status: "paused",
      bytesDownloaded: 0,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
      reason: "PAUSED_WAITING_FOR_NETWORK",
    });

    await expect(page.getByTestId(`local-model-progress-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    await expect(page.getByTestId(`local-model-force-cellular-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `npx playwright install chromium` (only if Chromium isn't already installed in this environment — see AGENTS.md), then:
`npx playwright test local-model-settings -g "metered-blocked|non-Wi-Fi pause"`
Expected: FAIL — `local-model-wifi-wait-*`/`local-model-force-cellular-*` testids don't exist without Task 1's changes. (If Task 1 already landed first, these will PASS immediately — that's fine, it just means Step 2 here is a confirmation step rather than a true red step; still run it to catch any E2E-specific wiring gap Task 1's unit test can't see, e.g. a `data-testid` typo.)

- [ ] **Step 3: Run the full local-model E2E spec to verify everything passes**

Run: `npx playwright test local-model-settings`
Expected: PASS (all tests in the file, including the two new ones)

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/local-model-settings.spec.ts
git commit -m "test(local-model): add E2E coverage for the force-cellular override"
```
