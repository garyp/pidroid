/**
 * Journey: a catalog entry whose pinned artifact has been RE-PINNED since the
 * device downloaded it (new revision / new quant / new repo — e.g. the
 * Qwen3.5 MTP swap in commit cdc6fd8) must surface as "update available"
 * WITHOUT ever becoming unusable, and the user-started update must replace
 * the old artifact only after the replacement verifies.
 *
 * Runs against the REAL (default, committed) catalog on the default
 * "chromium" project/dev server — same choice, and same reasoning, as
 * local-model-variant-journey.spec.ts's module doc comment: catalog-data.json
 * already ships `qwen3.5-0.8b` pinned (`runtime: "llama-cpp"`, so the on-disk
 * artifact is `model.gguf`), which is exactly the entry the re-pin actually
 * happened to, and this filename does not appear in playwright.config.ts's
 * per-project testMatch/testIgnore lists. The constants below are hand-kept
 * in sync with that committed record — same "no shared import between this
 * Node-side spec and the Vite-processed browser bundle" rationale every other
 * local-model-* spec's doc comment gives.
 *
 * Why a journey (AGENTS.md's layer-4 triggers, all three present):
 *   - state that must survive a component unmount/remount — LocalModelSection
 *     genuinely unmounts on every tab change (App.tsx renders
 *     `tab === "settings" ? <SettingsView/> : ...`), and "update available"
 *     is re-derived from `localStorage` + `listDownloads()` on every remount,
 *     never from in-memory state;
 *   - a Settings-tab state affecting Chat-tab behaviour — a stale entry must
 *     stay selectable in the Active Model picker AND actually load in a real
 *     chat turn, which is the whole point of "never leave the user worse off"
 *     (a device that is offline / on metered data / short on storage keeps
 *     generating with what it already has);
 *   - a persistence cycle — the `pidroid:localModel:onDisk:<id>:<soc>` record
 *     is what the boot-time comparison reads, and its exact shape is pinned
 *     below with `toEqual`.
 *
 * How the re-pin is simulated: the catalog is baked into the bundle at build
 * time, so a spec cannot change it mid-run. It does not need to — the state a
 * re-pin PRODUCES on a device is exactly "the persisted on-disk record's
 * sha256 differs from the catalog's", which is what an app update leaves
 * behind. The spec writes that record directly (and re-registers the mocked
 * sha256 of the file itself to the same old hash, because the file on disk
 * really IS the old build) and reloads, which is precisely what the device
 * sees on its first boot after taking the update.
 *
 * Per AGENTS.md's journey-test policy this was written and run RED before any
 * of the implementation existed — see
 * .superpowers/sdd/stale-model-update-report.md for the failing output.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";
import type { LlmEvent } from "@pidroid/plugin-local-llm";

// Keep in sync with src/local-llm/catalog-data.json's committed
// "qwen3.5-0.8b" record and src/local-llm/catalog.ts's AUTHORED_MODELS entry
// for it (`runtime: "llama-cpp"` -> `model.gguf`, see `artifactFileName`).
const QWEN_ID = "qwen3.5-0.8b";
const QWEN_CATALOG_SHA256 = "ac7c9d7a1b3e3695bb3bd50f8ceaa97f9c93e99ccc3d3d1a620301b6dd6d3d86";
const QWEN_SIZE_BYTES = 549_698_976;

/** The sha256 of the build the device downloaded BEFORE the re-pin. Any
 * 64-hex value that is not the catalog's works — it stands in for the
 * pre-MTP artifact's hash. */
const QWEN_OLD_SHA256 = "0000000000000000000000000000000000000000000000000000000000000abc";

/** tauri-mock.ts's mockDownloadsRoot default. */
const DOWNLOADS_ROOT = "/mock/downloads-root";
/** qwen3.5-0.8b has no catalog variants, so `candidateSlots` always resolves
 * it to the single "portable" slot. */
const QWEN_PATH = `${DOWNLOADS_ROOT}/models/${QWEN_ID}/portable/model.gguf`;
/** Staging destination the update downloads to — `stagedUpdateRelativePath`
 * in src/local-llm/catalog.ts (`modelRelativePath` + STAGED_UPDATE_SUFFIX).
 * Hand-kept in sync, same as every other constant in this file. */
const QWEN_STAGED_PATH = `${QWEN_PATH}.pidroid-update-staged`;
const QWEN_STAGED_RELATIVE_PATH = `models/${QWEN_ID}/portable/model.gguf.pidroid-update-staged`;

/** Registered provider id — src/extensions-default/local-model-provider.ts's LOCAL_LLM_PROVIDER_ID. */
const LOCAL_LLM_PROVIDER_ID = "pidroid-local";

/** Placeholder text on the main editor textarea. */
const EDITOR_PLACEHOLDER = /Type a message/;

/** localStorage key LocalModelSection.tsx's `onDiskRecordStorageKey` writes —
 * the persisted "what is actually on disk for this slot" record whose sha256
 * the boot-time comparison checks against the CATALOG's. */
const ON_DISK_KEY = `pidroid:localModel:onDisk:${QWEN_ID}:portable`;

interface CompletedDownloadRow {
  downloadId: number;
  status: "complete";
  bytesDownloaded: number;
  totalBytes: number;
  absolutePath: string;
}

async function openSettings(page: Page): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByTestId(`local-model-row-${QWEN_ID}`)).toBeVisible({ timeout: 10_000 });
}

/** Drives the portable slot to "ready" the ordinary way (click Download,
 * register the matching sha256, emit "complete") — same sequence every other
 * local-model-* spec uses. Returns the completed row so the caller can
 * re-seed `list_downloads()` across the reload below. */
async function downloadAndVerify(page: Page): Promise<CompletedDownloadRow> {
  await page.getByTestId(`local-model-download-${QWEN_ID}-portable`).click();
  await expect(page.getByTestId(`local-model-cancel-${QWEN_ID}-portable`)).toBeVisible({ timeout: 5_000 });
  const downloadId = await page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());

  await page.evaluate(({ path, hex }) => window.__pidroidLocalModelMock.setSha256(path, hex), {
    path: QWEN_PATH,
    hex: QWEN_CATALOG_SHA256,
  });
  await page.evaluate(
    ({ downloadId, path, size }) =>
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: size,
        totalBytes: size,
        absolutePath: path,
      }),
    { downloadId, path: QWEN_PATH, size: QWEN_SIZE_BYTES },
  );

  await expect(page.getByTestId(`local-model-delete-${QWEN_ID}-portable`)).toBeVisible({ timeout: 5_000 });
  await expect(page.getByTestId(`local-model-update-${QWEN_ID}-portable`)).toHaveCount(0);
  return {
    downloadId,
    status: "complete",
    bytesDownloaded: QWEN_SIZE_BYTES,
    totalBytes: QWEN_SIZE_BYTES,
    absolutePath: QWEN_PATH,
  };
}

/**
 * Rewrites the persisted on-disk record to the PRE-re-pin hash and reloads —
 * the exact state an app update carrying a new catalog pin leaves on a device
 * that already downloaded the old artifact. `page.addInitScript` re-seeds the
 * mock's per-navigation closure state (`list_downloads()` rows and the file's
 * own sha256, which really is the OLD hash — the file was never touched), and
 * `localStorage` survives the reload on its own.
 */
async function simulateCatalogRepinAndReload(page: Page, rows: CompletedDownloadRow[]): Promise<void> {
  await page.evaluate(
    ({ key, hex }) => localStorage.setItem(key, JSON.stringify({ downloadedSha256: hex })),
    { key: ON_DISK_KEY, hex: QWEN_OLD_SHA256 },
  );
  await page.addInitScript(
    ({ rows, path, hex }) => {
      window.__pidroidLocalModelMock.seedListDownloads(rows);
      window.__pidroidLocalModelMock.setSha256(path, hex);
    },
    { rows, path: QWEN_PATH, hex: QWEN_OLD_SHA256 },
  );
  await page.reload();
  await waitForWorkerBoot(page);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
}

/** Drives the real Active Model picker to select pidroid-local's qwen3.5-0.8b
 * and Save — the picker's `<option disabled>` is driven by
 * LocalModelSection's `onReadyModelIdsChange`, so this only succeeds if a
 * STALE entry still counts as usable. */
async function selectQwenInPicker(page: Page): Promise<void> {
  const providerSelect = page.locator("#settings-provider");
  await expect(providerSelect).toBeVisible({ timeout: 10_000 });
  await providerSelect.selectOption(LOCAL_LLM_PROVIDER_ID);

  const modelSelect = page.locator("#settings-model");
  const optionValues = await modelSelect
    .locator("option")
    .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
  expect(optionValues).toContain(QWEN_ID);
  await modelSelect.selectOption(QWEN_ID);

  await page.getByTestId("settings-save").click();
  await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });
}

async function getGenerateCallCount(page: Page): Promise<number> {
  return page.evaluate(() => window.__pidroidLocalModelMock.getGenerateCallCount());
}

async function emitGenerateEvent(page: Page, callIndex: number, event: LlmEvent): Promise<void> {
  await page.evaluate(({ callIndex, event }) => window.__pidroidLocalModelMock.emitGenerateEvent(callIndex, event), {
    callIndex,
    event,
  });
}

/** `{ modelPath, runtime }` of the most recent `plugin:local-llm|load_model`
 * invoke — the exact call the real worker extension
 * (`local-model-provider.ts`'s `ensureModelLoaded`) makes right before
 * generating. Asserted with `toEqual` on the whole pair, per AGENTS.md's
 * recorded wire-shape bug shape. */
async function getLastLoadModelCall(page: Page): Promise<{ modelPath: string; runtime: string }> {
  return page.evaluate(() => {
    const calls = (
      window.__pidroidTauriCalls as { cmd: string; args: { modelPath?: string; runtime?: string } }[]
    ).filter((c) => c.cmd === "plugin:local-llm|load_model");
    const last = calls.at(-1);
    if (!last?.args.modelPath || !last.args.runtime) {
      throw new Error("no complete plugin:local-llm|load_model call recorded yet");
    }
    return { modelPath: last.args.modelPath, runtime: last.args.runtime };
  });
}

/** Sends one message and drives the local provider's generate stream to
 * completion — proves the STALE artifact is genuinely loadable end to end,
 * not merely rendered as if it were. */
async function runOneLocalTurn(page: Page, text: string, callIndex: number): Promise<void> {
  const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
  await textarea.fill(text);
  await page.getByRole("button", { name: "Send" }).click();
  await expect.poll(() => getGenerateCallCount(page), { timeout: 15_000 }).toBe(callIndex + 1);
  await emitGenerateEvent(page, callIndex, { type: "text_delta", text: "ok" });
  await emitGenerateEvent(page, callIndex, { type: "done" });
  await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
  await expect(textarea).toBeEnabled({ timeout: 5_000 });
}

/** Every `plugin:file-downloader|start_download` call's `relativePath` SINCE
 * THE LAST NAVIGATION, in invocation order — `window.__pidroidTauriCalls` is
 * re-initialized to `[]` inside tauri-mock.ts's IIFE, which `addInitScript`
 * re-runs on every `page.goto`/`reload` (see that file's top doc comment). So
 * after `simulateCatalogRepinAndReload` this is exactly "what the app started
 * downloading once it discovered the entry was stale", which is precisely the
 * "do not auto-download" claim worth asserting. */
async function startDownloadRelativePaths(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    (window.__pidroidTauriCalls as { cmd: string; args: { relativePath?: string } }[])
      .filter((c) => c.cmd === "plugin:file-downloader|start_download")
      .map((c) => String(c.args.relativePath)),
  );
}

/** Every recorded `plugin:file-downloader|promote_staged_file` call's
 * `absolutePath`, in invocation order. */
async function promoteStagedFileCalls(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    (window.__pidroidTauriCalls as { cmd: string; args: { absolutePath?: string } }[])
      .filter((c) => c.cmd === "plugin:file-downloader|promote_staged_file")
      .map((c) => String(c.args.absolutePath)),
  );
}

/** The raw persisted on-disk record, parsed. Asserted with `toEqual` (never
 * `toMatchObject`) — this branch's recorded bug shapes are persistence-cycle
 * and re-apply-path gaps, and an exact-match assertion is what catches a
 * record that silently grows/loses a field. */
async function readOnDiskRecord(page: Page): Promise<unknown> {
  return page.evaluate((key) => {
    const raw = localStorage.getItem(key);
    return raw === null ? null : JSON.parse(raw);
  }, ON_DISK_KEY);
}

test.describe("Local model — catalog re-pin surfaces as an update without breaking the model in hand", () => {
  test("a re-pinned entry becomes update-available, still loads in Chat, and the user-started update replaces it only after verifying", async ({
    page,
  }) => {
    // ── Step 1: download + verify the entry against the CURRENT catalog ───
    await openSettings(page);
    const row = await downloadAndVerify(page);
    expect(await readOnDiskRecord(page)).toEqual({ downloadedSha256: QWEN_CATALOG_SHA256 });

    // ── Step 2: the app updates, re-pinning this entry ────────────────────
    await simulateCatalogRepinAndReload(page, [row]);

    // The boot-time comparison is against the CATALOG hash, not the
    // last-verified one, so the entry lands in its own third state — neither
    // "ready" (no Update button would be offered) nor "not downloaded" (a
    // Download button and no Delete would be offered).
    await expect(page.getByTestId(`local-model-update-${QWEN_ID}-portable`)).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId(`local-model-delete-${QWEN_ID}-portable`)).toBeVisible();
    await expect(page.getByTestId(`local-model-download-${QWEN_ID}-portable`)).toHaveCount(0);
    // The stale file is untouched on disk — the record still names the OLD
    // build, because nothing has replaced it yet.
    expect(await readOnDiskRecord(page)).toEqual({ downloadedSha256: QWEN_OLD_SHA256 });

    // ── Step 3: the stale artifact is still fully usable from Chat ────────
    // (offline / metered / no-room device: this is the whole point)
    await selectQwenInPicker(page);
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");
    await runOneLocalTurn(page, "still works while an update is available", 0);
    await expect
      .poll(() => getLastLoadModelCall(page), { timeout: 5_000 })
      .toEqual({ modelPath: QWEN_PATH, runtime: "llama-cpp" });

    // ── Step 4: the user starts the update ────────────────────────────────
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.getByTestId(`local-model-update-${QWEN_ID}-portable`)).toBeVisible({ timeout: 15_000 });
    // Nothing auto-downloaded: discovering the entry is stale, a whole chat
    // turn, and two tab switches later, the app has started no download of
    // its own. The user has to ask.
    expect(await startDownloadRelativePaths(page)).toEqual([]);

    await page.getByTestId(`local-model-update-${QWEN_ID}-portable`).click();
    // Downloads to a STAGING path, not over the artifact in use.
    await expect
      .poll(() => startDownloadRelativePaths(page), { timeout: 5_000 })
      .toEqual([QWEN_STAGED_RELATIVE_PATH]);
    // ...and the old artifact stays usable while it runs — "Load now" is
    // rendered for every slot that has a loadable file, so its presence here
    // is the UI's own statement that the model in hand still works mid-update.
    // Delete is deliberately NOT offered in this window (Cancel is the control
    // for an update in flight — see handleDelete's doc comment), so Cancel is
    // what stands in for "the user is not stuck".
    await expect(page.getByTestId(`local-model-load-now-${QWEN_ID}`)).toBeVisible();
    await expect(page.getByTestId(`local-model-cancel-${QWEN_ID}-portable`)).toBeVisible();

    const updateDownloadId = await page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());
    await page.evaluate(({ path, hex }) => window.__pidroidLocalModelMock.setSha256(path, hex), {
      path: QWEN_STAGED_PATH,
      hex: QWEN_CATALOG_SHA256,
    });
    await page.evaluate(
      ({ downloadId, path, size }) =>
        window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
          status: "complete",
          bytesDownloaded: size,
          totalBytes: size,
          absolutePath: path,
        }),
      { downloadId: updateDownloadId, path: QWEN_STAGED_PATH, size: QWEN_SIZE_BYTES },
    );

    // ── Step 5: verified, then — and only then — promoted over the old file
    await expect(page.getByTestId(`local-model-update-${QWEN_ID}-portable`)).toHaveCount(0, { timeout: 10_000 });
    await expect(page.getByTestId(`local-model-delete-${QWEN_ID}-portable`)).toBeVisible();
    expect(await promoteStagedFileCalls(page)).toEqual([QWEN_STAGED_PATH]);
    expect(await readOnDiskRecord(page)).toEqual({ downloadedSha256: QWEN_CATALOG_SHA256 });

    // ── Step 6: the replacement survives a remount and still loads ────────
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.getByTestId(`local-model-delete-${QWEN_ID}-portable`)).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId(`local-model-update-${QWEN_ID}-portable`)).toHaveCount(0);
  });

  test("a failed update leaves the stale artifact in place, still update-available and still loadable", async ({
    page,
  }) => {
    await openSettings(page);
    const row = await downloadAndVerify(page);
    await simulateCatalogRepinAndReload(page, [row]);
    await expect(page.getByTestId(`local-model-update-${QWEN_ID}-portable`)).toBeVisible({ timeout: 15_000 });

    await page.getByTestId(`local-model-update-${QWEN_ID}-portable`).click();
    await expect.poll(() => startDownloadRelativePaths(page), { timeout: 5_000 }).toEqual([QWEN_STAGED_RELATIVE_PATH]);
    const updateDownloadId = await page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());

    // The device runs out of room for the second copy (5.9 GB for the 9B —
    // DownloadManager's own ERROR_INSUFFICIENT_SPACE).
    await page.evaluate(
      ({ downloadId }) =>
        window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
          status: "failed",
          bytesDownloaded: 0,
          totalBytes: 0,
          reason: "ERROR_INSUFFICIENT_SPACE",
        }),
      { downloadId: updateDownloadId },
    );

    // Back to update-available — NOT "not downloaded", and nothing promoted.
    await expect(page.getByTestId(`local-model-update-${QWEN_ID}-portable`)).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId(`local-model-notice-${QWEN_ID}-portable`)).toContainText(
      /ERROR_INSUFFICIENT_SPACE/,
    );
    await expect(page.getByTestId(`local-model-delete-${QWEN_ID}-portable`)).toBeVisible();
    expect(await promoteStagedFileCalls(page)).toEqual([]);
    // The persisted record still names the OLD build — the file on disk never
    // changed, so the bookkeeping must not claim otherwise.
    expect(await readOnDiskRecord(page)).toEqual({ downloadedSha256: QWEN_OLD_SHA256 });

    // And it still loads in Chat after the failure.
    await selectQwenInPicker(page);
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");
    await runOneLocalTurn(page, "still works after a failed update", 0);
    await expect
      .poll(() => getLastLoadModelCall(page), { timeout: 5_000 })
      .toEqual({ modelPath: QWEN_PATH, runtime: "llama-cpp" });
  });
});
