/**
 * E2E coverage for the Settings "Local model" section (Task 9's
 * `src/ui/LocalModelSection.tsx`) — download, verify, corrupt-detect,
 * cancel, delete, gated-download token handling, restart re-attach, and the
 * MTP badge.
 *
 * Catalog: the real committed `src/local-llm/catalog.ts` ships fully
 * unpinned (huggingface.co was proxy-blocked at authoring time — see that
 * file's module doc comment), so it cannot exercise the download/ready,
 * gated-download, or not-downloadable states at once. This suite runs
 * against catalog.ts's `PIDROID_E2E`-gated test override instead (see its
 * `E2E_TEST_AUTHORED_MODELS`/`E2E_TEST_CATALOG_DATA`). playwright.config.ts
 * runs this spec against a DEDICATED "chromium-local-model" project/dev
 * server with `PIDROID_E2E=1` — deliberately not set on the main dev server
 * every other spec uses, and not set for the Android suite either, both of
 * which must keep exercising the real (all-unpinned, no HF-token row)
 * catalog. Learned the hard way: an earlier version of this change set
 * `PIDROID_E2E=1` process-wide, and the test catalog's `requiresHfToken`
 * entry renders LocalModelSection's HF-token "Save" button, which collided
 * with `getByRole("button", { name: "Save" })` in a dozen unrelated Settings
 * specs (a second accessibly-named "Save" button on the same page). The
 * ids/fileNames/sha256 hex below are hand-kept in sync with the override —
 * there is no shared import between this Node-side spec file and the
 * Vite-processed browser bundle, so a change to one without the other will
 * surface as a failing assertion here, not a silent drift.
 *
 * Tauri IPC: `plugin:file-downloader|*` and `plugin:local-llm|status` are
 * mocked in tests/e2e/fixtures/tauri-mock.ts, scriptable via
 * `window.__pidroidLocalModelMock` — see that block's doc comment for the
 * full API and the Channel-handling rationale (DownloadEvents are delivered
 * by calling the real `Channel` instance's `.onmessage` directly).
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";

// Keep in sync with src/local-llm/catalog.ts's E2E_TEST_AUTHORED_MODELS /
// E2E_TEST_CATALOG_DATA (PIDROID_E2E-gated override).
const QWEN_0_6B_ID = "qwen3-0.6b"; // pinned, no HF token required
const QWEN_8B_ID = "qwen3-8b"; // pinned, requiresHfToken: true
const GEMMA_UNPINNED_ID = "gemma-4-e2b-it"; // left unpinned
const LLAMA_CPP_ID = "llama-guard-7b-gguf"; // pinned, runtime: "llama-cpp" (Task 9)
// The on-disk filename every model normalizes to, WITHIN its soc-specific
// folder. Per the local-model-variant-coexistence work's Task 1,
// `modelRelativePath(entry, soc)` in src/local-llm/catalog.ts returns
// `models/<id>/<soc>/model.litertlm` — the soc segment is REQUIRED (each
// variant now lives in its own folder so both a portable and a
// hardware-optimized build can coexist on disk). QWEN_0_6B_ID has no catalog
// variants, so `candidateSlots` always resolves it to the single "portable"
// slot — this fixture only ever needs that one soc segment. Do NOT use the
// remote source filename here.
const MODEL_ON_DISK_FILENAME = "model.litertlm";
// Remote SOURCE filename (a substring of qwen3-8b's download URL), used only
// to assert start_download() requested the right artifact — NOT an on-disk path.
const QWEN_8B_FILENAME = "qwen3-8b.litertlm";
const QWEN_0_6B_SIZE_BYTES = 600_000_000;
const QWEN_8B_SIZE_BYTES = 8_000_000_000;
const QWEN_0_6B_SHA256 = "111111111111111111111111111111111111111111111111111111111111111a";

// tauri-mock.ts's mockDownloadsRoot default — get_downloads_root() always
// returns this unless a test calls window.__pidroidLocalModelMock.setDownloadsRoot().
const DOWNLOADS_ROOT = "/mock/downloads-root";

function expectedModelPath(id: string, fileName: string): string {
  return `${DOWNLOADS_ROOT}/models/${id}/portable/${fileName}`;
}

const QWEN_0_6B_PATH = expectedModelPath(QWEN_0_6B_ID, MODEL_ON_DISK_FILENAME);

/** Navigates to the app, waits for worker boot, and opens the Settings view
 * where LocalModelSection lives (see src/ui/SettingsView.tsx). */
async function openSettings(page: Page): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByTestId(`local-model-row-${QWEN_0_6B_ID}`)).toBeVisible({ timeout: 10_000 });
}

/** Clicks Download for `id` and waits for the Cancel button to appear —
 * the reliable "startDownload's promise resolved with a real downloadId"
 * signal (the Cancel button is hidden while downloadId is still the -1
 * PENDING_DOWNLOAD_ID placeholder; see LocalModelSection.tsx). Returns the
 * assigned downloadId (read back via the mock's counter, not guessed). */
async function startDownloadAndGetId(page: Page, id: string): Promise<number> {
  await page.getByTestId(`local-model-download-${id}-portable`).click();
  await expect(page.getByTestId(`local-model-cancel-${id}-portable`)).toBeVisible({ timeout: 5_000 });
  return page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());
}

async function emitEvent(
  page: Page,
  downloadId: number,
  event: { status: string; bytesDownloaded: number; totalBytes: number; reason?: string; absolutePath?: string },
): Promise<void> {
  await page.evaluate(
    ({ downloadId, event }) => window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, event),
    { downloadId, event },
  );
}

test.describe("Settings — Local model", () => {
  test("happy path: download → running progress → complete → verifying → ready", async ({ page }) => {
    await openSettings(page);

    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    // Register the matching sha256 BEFORE the "complete" event fires —
    // verifyDownloadedFile calls sha256() as soon as it sees the event.
    await page.evaluate(
      ({ path, hex }) => window.__pidroidLocalModelMock.setSha256(path, hex),
      { path: QWEN_0_6B_PATH, hex: QWEN_0_6B_SHA256 },
    );

    const progress = page.getByTestId(`local-model-progress-${QWEN_0_6B_ID}-portable`);

    await emitEvent(page, downloadId, { status: "running", bytesDownloaded: 100_000_000, totalBytes: QWEN_0_6B_SIZE_BYTES });
    await expect(progress).toHaveJSProperty("value", 100_000_000);

    await emitEvent(page, downloadId, { status: "running", bytesDownloaded: 400_000_000, totalBytes: QWEN_0_6B_SIZE_BYTES });
    await expect(progress).toHaveJSProperty("value", 400_000_000);

    await emitEvent(page, downloadId, {
      status: "complete",
      bytesDownloaded: QWEN_0_6B_SIZE_BYTES,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
      absolutePath: QWEN_0_6B_PATH,
    });

    // Briefly "verifying" (sha256 in flight), then "ready" once it matches.
    await expect(page.getByTestId(`local-model-delete-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
    await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });

  test("MTP badge: active backend + speculative decoding shown once ready", async ({ page }) => {
    // llmStatus is fetched once at mount (LocalModelSection's boot effect),
    // so it must be seeded BEFORE navigation — an extra addInitScript
    // registered here runs after the fixture's base mock script (see
    // tauri-mock.ts's window.__pidroidLocalModelMock doc comment on
    // registration order), both before the app's own bundle executes.
    await page.addInitScript(
      ({ modelPath }) => {
        window.__pidroidLocalModelMock.setLocalLlmStatus({
          loaded: true,
          modelPath,
          activeBackend: "npu",
          supportsSpeculativeDecoding: true,
        });
      },
      { modelPath: QWEN_0_6B_PATH },
    );

    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);
    await page.evaluate(
      ({ path, hex }) => window.__pidroidLocalModelMock.setSha256(path, hex),
      { path: QWEN_0_6B_PATH, hex: QWEN_0_6B_SHA256 },
    );
    await emitEvent(page, downloadId, {
      status: "complete",
      bytesDownloaded: QWEN_0_6B_SIZE_BYTES,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
      absolutePath: QWEN_0_6B_PATH,
    });

    const badge = page.getByTestId(`local-model-badge-${QWEN_0_6B_ID}-portable`);
    await expect(badge).toBeVisible({ timeout: 5_000 });
    await expect(badge).toHaveText("Active backend: npuMTP: supported");
  });

  test("Load now: success updates the badge with detected MTP support", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);
    await page.evaluate(
      ({ path, hex }) => window.__pidroidLocalModelMock.setSha256(path, hex),
      { path: QWEN_0_6B_PATH, hex: QWEN_0_6B_SHA256 },
    );
    await emitEvent(page, downloadId, {
      status: "complete",
      bytesDownloaded: QWEN_0_6B_SIZE_BYTES,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
      absolutePath: QWEN_0_6B_PATH,
    });
    await expect(page.getByTestId(`local-model-delete-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });

    await page.evaluate(
      ({ modelPath }) => {
        window.__pidroidLocalModelMock.setLoadModelResult({
          activeBackend: "npu",
          supportsSpeculativeDecoding: true,
        });
        window.__pidroidLocalModelMock.setLocalLlmStatus({
          loaded: true,
          modelPath,
          activeBackend: "npu",
          supportsSpeculativeDecoding: true,
        });
      },
      { modelPath: QWEN_0_6B_PATH },
    );

    await page.getByTestId(`local-model-load-now-${QWEN_0_6B_ID}`).click();

    const badge = page.getByTestId(`local-model-badge-${QWEN_0_6B_ID}-portable`);
    await expect(badge).toBeVisible({ timeout: 5_000 });
    await expect(badge).toContainText("Active backend: npu");
    await expect(badge).toContainText("MTP: supported");
  });

  test("Load now: forced-MTP-unsupported failure shows the specific notice", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);
    await page.evaluate(
      ({ path, hex }) => window.__pidroidLocalModelMock.setSha256(path, hex),
      { path: QWEN_0_6B_PATH, hex: QWEN_0_6B_SHA256 },
    );
    await emitEvent(page, downloadId, {
      status: "complete",
      bytesDownloaded: QWEN_0_6B_SIZE_BYTES,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
      absolutePath: QWEN_0_6B_PATH,
    });
    await expect(page.getByTestId(`local-model-delete-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });

    await page.evaluate(() =>
      window.__pidroidLocalModelMock.failNextLoadModel(
        'model does not support speculative decoding (MTP): "qwen3-0.6b"',
      ),
    );

    await page.getByTestId(`local-model-load-now-${QWEN_0_6B_ID}`).click();

    await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}-portable`)).toHaveText(
      'This model doesn\'t support MTP (multi-token prediction). Switch "Speculative decoding" to Auto or Off in Settings → Local model.',
      { timeout: 5_000 },
    );
  });

  test("failure path: failed event shows reason, retry available", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, {
      status: "failed",
      bytesDownloaded: 0,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
      reason: "ENOSPC",
    });

    await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}-portable`)).toHaveText("Download failed: ENOSPC");
    // Reverted to idle: Download button is back and enabled — retry works.
    const downloadButton = page.getByTestId(`local-model-download-${QWEN_0_6B_ID}-portable`);
    await expect(downloadButton).toBeEnabled();
    await downloadButton.click();
    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
  });

  test("corrupt path: sha256 mismatch removes the file and reverts to not-downloaded", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    // Deliberately do NOT register a matching sha256 for QWEN_0_6B_PATH —
    // the mock's default response for an unregistered path is a hash that
    // can never match a real catalog sha256 (see tauri-mock.ts).
    await emitEvent(page, downloadId, {
      status: "complete",
      bytesDownloaded: QWEN_0_6B_SIZE_BYTES,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
      absolutePath: QWEN_0_6B_PATH,
    });

    await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}-portable`)).toHaveText("Corrupt download, retry", {
      timeout: 5_000,
    });
    // Back to not-downloaded — the Download button is showing again.
    await expect(page.getByTestId(`local-model-download-${QWEN_0_6B_ID}-portable`)).toBeVisible();

    // removeDownload was called for the corrupt file's downloadId.
    const removeCalls = await page.evaluate(
      () =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|remove_download",
        ),
    );
    expect(removeCalls.some((c) => c.args.downloadId === downloadId)).toBe(true);
  });

  test("cancel path: cancel during download returns to idle", async ({ page }) => {
    await openSettings(page);
    await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`).click();

    await expect(page.getByTestId(`local-model-download-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
    await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });

  test("failed-cancel path: cancelDownload rejection keeps downloading state, retry-cancel succeeds", async ({
    page,
  }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await page.evaluate((id) => window.__pidroidLocalModelMock.failNextCancel(id), downloadId);

    await page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`).click();
    await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}-portable`)).toContainText("Cancel failed", {
      timeout: 5_000,
    });
    // Still downloading — the progress bar/cancel button, not the Download
    // button, are showing.
    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    await expect(page.getByTestId(`local-model-download-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);

    // Retry: the one-shot failure flag was consumed, so this cancel succeeds.
    await page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`).click();
    await expect(page.getByTestId(`local-model-download-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
  });

  test("blocked_metered path: shows an override that force-resumes via the plugin", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "blocked_metered", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await expect(page.getByTestId(`local-model-wifi-wait-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    const overrideBtn = page.getByTestId(`local-model-force-cellular-${QWEN_0_6B_ID}-portable`);
    await expect(overrideBtn).toBeVisible();

    await overrideBtn.click();

    // force_resume is a TRUE resume: it resolves with the SAME downloadId
    // (mock and real engine alike — see DownloadEngine.kt's forceResume),
    // and the UI re-watches that id (Cancel button reappears once its
    // PENDING_DOWNLOAD_ID placeholder resolves).
    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
    const forceResumeCalls = await page.evaluate(
      (id) =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|force_resume" && c.args.downloadId === id,
        ),
      downloadId,
    );
    expect(forceResumeCalls.length).toBe(1);
    // No cancel_download/start_download calls for this — force_resume owns
    // the whole restart internally now.
    const cancelCalls = await page.evaluate(
      () => (window.__pidroidTauriCalls as { cmd: string }[]).filter((c) => c.cmd === "plugin:file-downloader|cancel_download").length,
    );
    expect(cancelCalls).toBe(0);
    // handleForceResume does not optimistically reset downloadState on a
    // successful resolve (see LocalModelSection.tsx) — the wifi-wait hint
    // only clears once a status event arrives for the (same) downloadId the
    // resume resolved with, like every other state transition driven by
    // handleDownloadEvent.
    const newDownloadId = await page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());
    await emitEvent(page, newDownloadId, { status: "running", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });
    await expect(page.getByTestId(`local-model-wifi-wait-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });

  test("retrying path: shows a retry-now button that force-resumes", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "retrying", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await expect(page.getByTestId(`local-model-retrying-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    const retryBtn = page.getByTestId(`local-model-retry-now-${QWEN_0_6B_ID}-portable`);
    await expect(retryBtn).toBeVisible();

    await retryBtn.click();

    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
    const forceResumeCalls = await page.evaluate(
      (id) =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|force_resume" && c.args.downloadId === id,
        ),
      downloadId,
    );
    expect(forceResumeCalls.length).toBe(1);
  });

  test("blocked_metered path with bytes downloaded: Start-over button calls forceRestart", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    // Non-zero bytesDownloaded is what gates the "Start over instead" button
    // on — see LocalModelSection.tsx's render (only shown when
    // state.bytesDownloaded > 0 for a blocked_metered/retrying row).
    await emitEvent(page, downloadId, {
      status: "blocked_metered",
      bytesDownloaded: 100_000_000,
      totalBytes: QWEN_0_6B_SIZE_BYTES,
    });

    const restartBtn = page.getByTestId(`local-model-force-restart-${QWEN_0_6B_ID}-portable`);
    await expect(restartBtn).toBeVisible();

    await restartBtn.click();

    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });

    // forceRestart was called (not forceResume) for the ORIGINAL downloadId.
    const forceRestartCalls = await page.evaluate(
      (id) =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|force_restart" && c.args.downloadId === id,
        ),
      downloadId,
    );
    expect(forceRestartCalls.length).toBe(1);
    const forceResumeCallsForOriginal = await page.evaluate(
      (id) =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|force_resume" && c.args.downloadId === id,
        ),
      downloadId,
    );
    expect(forceResumeCallsForOriginal.length).toBe(0);

    // Progress resets to 0 once an event fires for the downloadId
    // force_restart resolved with (the SAME id — the UIDT engine restarts
    // the existing download in place). handleForceRestart optimistically
    // zeroes bytesDownloaded client-side, and the restarted download's own
    // "running" event should keep it at 0.
    const newDownloadId = await page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());
    await emitEvent(page, newDownloadId, { status: "running", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });
    const progress = page.getByTestId(`local-model-progress-${QWEN_0_6B_ID}-portable`);
    await expect(progress).toHaveJSProperty("value", 0);
  });

  test("pause path: Pause button pauses a running download, shows Paused + Resume", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "running", bytesDownloaded: 100_000_000, totalBytes: QWEN_0_6B_SIZE_BYTES });

    const pauseBtn = page.getByTestId(`local-model-pause-${QWEN_0_6B_ID}-portable`);
    await expect(pauseBtn).toBeVisible();

    await pauseBtn.click();

    const pauseCalls = await page.evaluate(
      (id) =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|pause_download" && c.args.downloadId === id,
        ),
      downloadId,
    );
    expect(pauseCalls.length).toBe(1);

    // handlePause has no new downloadId to bridge toward (pauseDownload
    // resolves void) — the UI only flips to "Paused" once the real "paused"
    // DownloadEvent arrives, same downloadId throughout.
    await expect(page.getByTestId(`local-model-paused-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
    await emitEvent(page, downloadId, { status: "paused", bytesDownloaded: 100_000_000, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await expect(page.getByTestId(`local-model-paused-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    await expect(page.getByTestId(`local-model-resume-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    await expect(pauseBtn).toHaveCount(0);
    // Cancel stays available alongside Paused/Resume.
    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible();
  });

  test("resume path: Resume button unpauses via the plugin and preserves progress", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "paused", bytesDownloaded: 250_000_000, totalBytes: QWEN_0_6B_SIZE_BYTES });
    const resumeBtn = page.getByTestId(`local-model-resume-${QWEN_0_6B_ID}-portable`);
    await expect(resumeBtn).toBeVisible();

    await resumeBtn.click();

    // unpause_download is a TRUE resume: it resolves with the SAME
    // downloadId (mirrors force_resume) — Cancel button reappears once its
    // PENDING_DOWNLOAD_ID placeholder resolves.
    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
    await expect(page.getByTestId(`local-model-paused-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
    const unpauseCalls = await page.evaluate(
      (id) =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|unpause_download" && c.args.downloadId === id,
        ),
      downloadId,
    );
    expect(unpauseCalls.length).toBe(1);

    // Unlike forceRestart, handleResume PRESERVES bytesDownloaded — the
    // optimistic update carries it over, and the progress bar should already
    // reflect it even before any new event arrives for the resolved id.
    const progress = page.getByTestId(`local-model-progress-${QWEN_0_6B_ID}-portable`);
    await expect(progress).toHaveJSProperty("value", 250_000_000);

    const newDownloadId = await page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());
    await emitEvent(page, newDownloadId, { status: "running", bytesDownloaded: 260_000_000, totalBytes: QWEN_0_6B_SIZE_BYTES });
    await expect(progress).toHaveJSProperty("value", 260_000_000);
  });

  test("failed-pause path: pauseDownload rejection keeps downloading state, retry-pause succeeds", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);
    await emitEvent(page, downloadId, { status: "running", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await page.evaluate((id) => window.__pidroidLocalModelMock.failNextPause(id), downloadId);

    const pauseBtn = page.getByTestId(`local-model-pause-${QWEN_0_6B_ID}-portable`);
    await pauseBtn.click();
    await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}-portable`)).toContainText("Pause failed", {
      timeout: 5_000,
    });
    // Still running/unpaused — Pause button (not Resume) is showing.
    await expect(pauseBtn).toBeVisible();
    await expect(page.getByTestId(`local-model-resume-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);

    // Retry: the one-shot failure flag was consumed, so this pause succeeds.
    await pauseBtn.click();
    const pauseCalls = await page.evaluate(
      (id) =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|pause_download" && c.args.downloadId === id,
        ),
      downloadId,
    );
    expect(pauseCalls.length).toBe(2);
  });

  test("failed-resume path: unpauseDownload rejection keeps Paused state, retry-resume succeeds", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);
    await emitEvent(page, downloadId, { status: "paused", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await page.evaluate((id) => window.__pidroidLocalModelMock.failNextUnpause(id), downloadId);

    const resumeBtn = page.getByTestId(`local-model-resume-${QWEN_0_6B_ID}-portable`);
    await resumeBtn.click();
    await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}-portable`)).toContainText("Couldn't resume the download", {
      timeout: 5_000,
    });
    // Still paused — the failed unpause reverts the optimistic update.
    await expect(page.getByTestId(`local-model-paused-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    await expect(resumeBtn).toBeVisible();

    // Retry: the one-shot failure flag was consumed, so this resume succeeds.
    await resumeBtn.click();
    await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
  });

  test("Pause button is absent for blocked_metered/retrying/blocked_no_network states", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "blocked_metered", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });
    await expect(page.getByTestId(`local-model-pause-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);

    await emitEvent(page, downloadId, { status: "retrying", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });
    await expect(page.getByTestId(`local-model-pause-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);

    await emitEvent(page, downloadId, { status: "blocked_no_network", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });
    await expect(page.getByTestId(`local-model-pause-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });

  test("blocked_no_network path: shows a message with no override", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "blocked_no_network", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await expect(page.getByTestId(`local-model-no-network-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    await expect(page.getByTestId(`local-model-force-cellular-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
    await expect(page.getByTestId(`local-model-retry-now-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });

  test("a plain queued status shows no override", async ({ page }) => {
    await openSettings(page);
    const downloadId = await startDownloadAndGetId(page, QWEN_0_6B_ID);

    await emitEvent(page, downloadId, { status: "queued", bytesDownloaded: 0, totalBytes: QWEN_0_6B_SIZE_BYTES });

    await expect(page.getByTestId(`local-model-progress-${QWEN_0_6B_ID}-portable`)).toBeVisible();
    await expect(page.getByTestId(`local-model-force-cellular-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
    await expect(page.getByTestId(`local-model-retry-now-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
  });

  test("token row: gated entry disabled without token, save/mask/download-header/clear", async ({ page }) => {
    await openSettings(page);

    const gatedDownload = page.getByTestId(`local-model-download-${QWEN_8B_ID}-portable`);
    await expect(gatedDownload).toBeDisabled();

    const tokenInput = page.getByTestId("local-model-hf-token-input");
    const testToken = "hf_e2e_test_token_value";
    await tokenInput.fill(testToken);
    await page.getByTestId("local-model-hf-token-save").click();
    await expect(page.locator(".settings-hint", { hasText: "Saved." })).toBeVisible({ timeout: 5_000 });

    // Masked display: the input never re-renders the raw token — it's
    // cleared, and the placeholder switches to the "already saved" hint.
    await expect(tokenInput).toHaveValue("");
    await expect(tokenInput).toHaveAttribute("placeholder", "Token set — leave blank to keep");

    // Gated download is now enabled and includes the Authorization header.
    await expect(gatedDownload).toBeEnabled();
    await gatedDownload.click();
    await expect(page.getByTestId(`local-model-cancel-${QWEN_8B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
    // Progress bar reflects this entry's own (larger) catalog size, not a
    // stale value carried over from the qwen3-0.6b row.
    await expect(page.getByTestId(`local-model-progress-${QWEN_8B_ID}-portable`)).toHaveJSProperty("max", QWEN_8B_SIZE_BYTES);

    const startCalls = await page.evaluate(
      () =>
        (
          window.__pidroidTauriCalls as {
            cmd: string;
            args: { url?: string; headers?: Record<string, string> };
          }[]
        ).filter((c) => c.cmd === "plugin:file-downloader|start_download"),
    );
    const gatedCall = startCalls.find((c) => c.args.url?.includes(QWEN_8B_FILENAME));
    expect(gatedCall?.args.headers?.Authorization).toBe(`Bearer ${testToken}`);

    // Cancel the gated download back to idle so the later "Clear disables
    // the download button again" assertion has a Download button to find.
    await page.getByTestId(`local-model-cancel-${QWEN_8B_ID}-portable`).click();
    await expect(gatedDownload).toBeVisible({ timeout: 5_000 });

    // Reload (within the same test's browsing context — sessionStorage-backed
    // Stronghold mock survives it, like the real on-device vault survives a
    // worker restart): the saved token is echoed back, masked, without
    // re-saving.
    await page.reload();
    await waitForWorkerBoot(page);
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    const tokenInputAfterReload = page.getByTestId("local-model-hf-token-input");
    await expect(tokenInputAfterReload).toHaveAttribute("placeholder", "Token set — leave blank to keep", {
      timeout: 10_000,
    });
    await expect(tokenInputAfterReload).toHaveValue("");

    // Clear: the gated download disables again.
    await page.getByTestId("local-model-hf-token-clear").click();
    await expect(page.locator(".settings-hint", { hasText: "Cleared." })).toBeVisible({ timeout: 5_000 });
    await expect(page.getByTestId(`local-model-download-${QWEN_8B_ID}-portable`)).toBeDisabled();
  });

  test("restart re-attach: a persisted in-flight download resumes progress without user action", async ({
    page,
  }) => {
    const persistedDownloadId = 555;

    // Seed BEFORE navigation: list_downloads() must already report the
    // running row, and localStorage must already carry the entry->downloadId
    // mapping, before LocalModelSection's mount effect runs. Registered
    // after the fixture's own addInitScript (tauriMockInitScript), so
    // window.__pidroidLocalModelMock already exists by the time this runs —
    // both still execute before the app's own bundle, on the same
    // navigation. See tauri-mock.ts's doc comment for the ordering argument.
    await page.addInitScript(
      ({ id, sizeBytes, entryId }) => {
        window.__pidroidLocalModelMock.seedListDownloads([
          { downloadId: id, status: "running", bytesDownloaded: 150_000_000, totalBytes: sizeBytes },
        ]);
        localStorage.setItem(`pidroid:localModel:activeDownload:${entryId}:portable`, String(id));
      },
      { id: persistedDownloadId, sizeBytes: QWEN_0_6B_SIZE_BYTES, entryId: QWEN_0_6B_ID },
    );

    await openSettings(page);

    // Progress bar already shows the seeded values — no click needed.
    const progress = page.getByTestId(`local-model-progress-${QWEN_0_6B_ID}-portable`);
    await expect(progress).toBeVisible({ timeout: 5_000 });
    await expect(progress).toHaveJSProperty("value", 150_000_000);
    await expect(progress).toHaveJSProperty("max", QWEN_0_6B_SIZE_BYTES);

    // watch_download was called with the persisted id to keep receiving events.
    const watchCalls = await page.evaluate(
      () =>
        (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).filter(
          (c) => c.cmd === "plugin:file-downloader|watch_download",
        ),
    );
    expect(watchCalls.some((c) => c.args.downloadId === persistedDownloadId)).toBe(true);
  });

  test("restart re-attach: a persisted blocked_metered download shows the override immediately, with no event", async ({
    page,
  }) => {
    const persistedDownloadId = 556;

    await page.addInitScript(
      ({ id, sizeBytes, entryId }) => {
        window.__pidroidLocalModelMock.seedListDownloads([
          { downloadId: id, status: "blocked_metered", bytesDownloaded: 0, totalBytes: sizeBytes },
        ]);
        localStorage.setItem(`pidroid:localModel:activeDownload:${entryId}:portable`, String(id));
      },
      { id: persistedDownloadId, sizeBytes: QWEN_0_6B_SIZE_BYTES, entryId: QWEN_0_6B_ID },
    );

    await openSettings(page);

    // No emitDownloadEvent call anywhere in this test — the classification
    // must come straight from the seeded listDownloads() row, proving
    // DownloadEntry/DownloadEvent are symmetric (the whole point of moving
    // classification into cursorToEntry, shared by both entry points).
    await expect(page.getByTestId(`local-model-wifi-wait-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
    await expect(page.getByTestId(`local-model-force-cellular-${QWEN_0_6B_ID}-portable`)).toBeVisible();
  });

  test("unpinned entry renders as not-downloadable", async ({ page }) => {
    await openSettings(page);

    const row = page.getByTestId(`local-model-row-${GEMMA_UNPINNED_ID}`);
    await expect(row).toBeVisible();
    await expect(row).toContainText("Not yet available (catalog entry not pinned)");
    await expect(page.getByTestId(`local-model-download-${GEMMA_UNPINNED_ID}-portable`)).toHaveCount(0);
  });

  // Task 9 (docs/superpowers/plans/2026-07-31-local-llm-llama-cpp.md): the
  // runtime badge and its runtime-scoped backend label. A litert-lm row must
  // show its catalog `backends` list (NPU/GPU/CPU-shaped); a llama-cpp row
  // must NEVER show "GPU"/"NPU" — the llama.cpp plugin build only supports
  // CPU inference on Android today (Tasks 5/6 of the same plan), so showing
  // a GPU/NPU backend for it would be a lie a user could act on. See
  // LocalModelSection.tsx's `formatBackendsLabel` doc comment.
  test("runtime badge and backend label are runtime-scoped", async ({ page }) => {
    await openSettings(page);

    // litert-lm row: raw runtime value, backends list built from the
    // catalog's own `backends: ["gpu", "cpu"]` (see E2E_TEST_AUTHORED_MODELS).
    await expect(page.getByTestId(`local-model-runtime-${QWEN_0_6B_ID}-portable`)).toHaveText("litert-lm");
    await expect(page.getByTestId(`local-model-backends-${QWEN_0_6B_ID}-portable`)).toHaveText("GPU / CPU");

    // llama-cpp row: raw runtime value, backend label hardcoded to
    // "CPU-only on Android" regardless of what the catalog's own `backends`
    // field says (this fixture's is `["cpu"]`, but the label must not just
    // echo it — see the doc comment above).
    await expect(page.getByTestId(`local-model-row-${LLAMA_CPP_ID}`)).toBeVisible();
    await expect(page.getByTestId(`local-model-runtime-${LLAMA_CPP_ID}-portable`)).toHaveText("llama-cpp");
    await expect(page.getByTestId(`local-model-backends-${LLAMA_CPP_ID}-portable`)).toHaveText("CPU-only on Android");
  });

  // Fix round 1 (Task 9 review, Important 1): `llama-guard-7b-gguf`'s
  // portable slot is `runtime: "llama-cpp"` (its PARENT entry's runtime),
  // but its `google-tensor-g5` VARIANT is authored with the OPPOSITE
  // runtime, `"litert-lm"` (see catalog.ts's E2E_TEST_CATALOG_DATA doc
  // comment). This is the only test in the suite that can tell
  // `runtimeForSlot(entry, slot.soc)` (correct) apart from `entry.runtime`
  // (wrong, but would still pass every other local-model E2E test) —
  // a reviewer's mutation test proved that gap by swapping the two call
  // sites in LocalModelSection.tsx and watching every other test here stay
  // green. Requires a matching device SoC to be seeded BEFORE navigation so
  // `candidateSlots` resolves the Tensor variant at all — same ordering
  // requirement as local-model-variant-journey.spec.ts's `seedDeviceSoc`.
  test("a variant's own runtime overrides its parent's on the badge/backend label", async ({ page }) => {
    await page.addInitScript(() => {
      window.__pidroidLocalModelMock.setDeviceSoc({
        socManufacturer: "Google",
        socModel: "Tensor G5",
        hardware: "zuma",
        board: "zuma",
      });
    });
    await openSettings(page);

    // Portable slot: the PARENT's own runtime, llama-cpp — CPU-only label.
    await expect(page.getByTestId(`local-model-runtime-${LLAMA_CPP_ID}-portable`)).toHaveText("llama-cpp");
    await expect(page.getByTestId(`local-model-backends-${LLAMA_CPP_ID}-portable`)).toHaveText("CPU-only on Android");

    // Tensor variant slot: its OWN runtime, litert-lm — NOT the parent's
    // llama-cpp, and NOT "CPU-only on Android". If either call site in
    // LocalModelSection.tsx read `entry.runtime` instead of
    // `runtimeForSlot(entry, slot.soc)`, this row would (wrongly) show
    // "llama-cpp" / "CPU-only on Android" too.
    await expect(page.getByTestId(`local-model-runtime-${LLAMA_CPP_ID}-google-tensor-g5`)).toHaveText("litert-lm");
    await expect(page.getByTestId(`local-model-backends-${LLAMA_CPP_ID}-google-tensor-g5`)).toHaveText(
      "NPU / GPU / CPU",
    );
  });
});
