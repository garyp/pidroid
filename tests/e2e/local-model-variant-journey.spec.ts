/**
 * Journey: Settings "Local model" per-SoC hardware-optimized build toggle
 * (Task 8 of docs/superpowers/plans/2026-07-25-per-soc-model-selection.md).
 *
 * Unlike local-model-settings.spec.ts and its siblings, this spec runs
 * against the REAL (default, committed) catalog, not catalog.ts's
 * PIDROID_E2E-gated test override — src/local-llm/catalog-data.json already
 * ships "gemma-4-e2b-it" pinned with a real "google-tensor-g5" variant (see
 * that file), which is exactly the fixture this journey needs, and this
 * filename does not appear in playwright.config.ts's per-project
 * testMatch/testIgnore lists, so it runs on the default "chromium"
 * project/dev server (no PIDROID_E2E=1). The constants below are hand-kept
 * in sync with catalog-data.json's committed gemma-4-e2b-it record — same
 * "no shared import between this Node-side spec and the Vite-processed
 * browser bundle" rationale the other local-model-* specs' doc comments give.
 *
 * New mock infrastructure (tests/e2e/fixtures/tauri-mock.ts):
 *   plugin:local-llm|get_device_soc — scriptable via
 *   window.__pidroidLocalModelMock.setDeviceSoc(soc); defaults to the
 *   desktop stub's all-null shape (see LocalLlm::get_device_soc in
 *   tauri-plugin-local-llm/src/desktop.rs), which is why every other
 *   local-model-* spec keeps resolving "portable" without needing to know
 *   this command exists at all.
 *
 * plugin:file-downloader|start_download's requested `url` needs no new
 * recording — every invoke() call (including its args) is already logged to
 * window.__pidroidTauriCalls (see tauri-mock.ts's spy log), the same
 * mechanism local-model-settings.spec.ts's "token row" test already uses to
 * assert a start_download call's Authorization header.
 *
 * Cross-tab load-bearing coverage (fix round 2, whole-branch review finding
 * #2): the design spec's Testing section requires proving that a variant
 * switched in Settings is the variant a REAL chat turn actually loads —
 * asserting on the mocked `plugin:local-llm|load_model` call's `modelPath`,
 * not just the Settings UI's own state. See "chat loads the variant last
 * selected in Settings" below, which reuses local-model-journey.spec.ts's
 * chat-driving pattern (select pidroid-local + the model in the Active Model
 * picker, send a message, drive plugin:local-llm|generate via
 * window.__pidroidLocalModelMock.emitGenerateEvent) against THIS spec's
 * real-catalog gemma-4-e2b-it fixture instead of that spec's PIDROID_E2E-only
 * qwen3-0.6b one.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";
import type { LlmEvent } from "@pidroid/plugin-local-llm";

// Keep in sync with src/local-llm/catalog-data.json's committed
// "gemma-4-e2b-it" record (the REAL catalog — see the module doc comment
// above for why this spec deliberately does not use catalog.ts's
// PIDROID_E2E-gated test override).
const GEMMA_ID = "gemma-4-e2b-it";
const GEMMA_TENSOR_URL =
  "https://huggingface.co/litert-community/gemma-4-E2B-it-litert-lm/resolve/main/gemma-4-E2B-it_Google_Tensor_G5.litertlm";
const GEMMA_PORTABLE_SHA256 = "181938105e0eefd105961417e8da75903eacda102c4fce9ce90f50b97139a63c";
const GEMMA_TENSOR_SHA256 = "af1082986639ecde7db95d91be6fe54f8b6b458104734c5bafc204e69d6852dc";

// Registered provider id — src/extensions-default/local-model-provider.ts's LOCAL_LLM_PROVIDER_ID.
const LOCAL_LLM_PROVIDER_ID = "pidroid-local";

/** Placeholder text on the main editor textarea. */
const EDITOR_PLACEHOLDER = /Type a message/;

const PIXEL_SOC = { socManufacturer: "Google", socModel: "Tensor G5", hardware: "zuma", board: "zuma" };

/**
 * Seeds the mocked device SoC BEFORE the app's own bundle runs, so
 * LocalModelSection's boot effect — which calls getDeviceSoc() exactly once,
 * on mount — observes it on the very first render. Same ordering
 * requirement as local-model-settings.spec.ts's "restart re-attach" test:
 * setup.ts's fixture always registers tauriMockInitScript first, so
 * window.__pidroidLocalModelMock already exists before this extra
 * addInitScript call runs, on every subsequent navigation.
 */
async function seedDeviceSoc(page: Page, soc: typeof PIXEL_SOC): Promise<void> {
  await page.addInitScript((s) => {
    window.__pidroidLocalModelMock.setDeviceSoc(s);
  }, soc);
}

/** Navigates to the app, waits for worker boot, and opens the Settings view
 * where LocalModelSection lives (see src/ui/SettingsView.tsx). */
async function openLocalModelSettings(page: Page): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByTestId(`local-model-row-${GEMMA_ID}`)).toBeVisible({ timeout: 10_000 });
}

/** Clicks a slot's own Download button, registers the matching sha256 BEFORE
 * the "complete" event fires (verifyDownloadedFile calls sha256() as soon as
 * it sees the event), then emits "complete" and waits for the slot's Delete
 * button — i.e. drives one slot's row to "ready". Assumes Settings is
 * already open and `page` is on the row for `soc`. */
async function downloadAndVerifySlot(page: Page, entryId: string, soc: string, sha256Hex: string): Promise<void> {
  await page.getByTestId(`local-model-download-${entryId}-${soc}`).click();
  const downloadId = await page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());
  await page.evaluate(
    ({ id, soc, hex }) =>
      window.__pidroidLocalModelMock.setSha256(`/mock/downloads-root/models/${id}/${soc}/model.litertlm`, hex),
    { id: entryId, soc, hex: sha256Hex },
  );
  await page.evaluate(
    ({ id, soc, downloadId }) =>
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: `/mock/downloads-root/models/${id}/${soc}/model.litertlm`,
      }),
    { id: entryId, soc, downloadId },
  );
  await expect(page.getByTestId(`local-model-delete-${entryId}-${soc}`)).toBeVisible({ timeout: 5_000 });
}

/** Completes a download that's ALREADY in flight for `soc` — e.g. one
 * auto-started by `handlePreferHardwareToggle` (fix #1) rather than by
 * clicking that slot's own Download button, which by the time this runs no
 * longer exists (replaced by a Cancel button) — by registering the matching
 * sha256 and emitting "complete" on the most recently assigned downloadId,
 * then waits for the slot's Delete button. */
async function completeAutoStartedDownload(page: Page, entryId: string, soc: string, sha256Hex: string): Promise<void> {
  await expect(page.getByTestId(`local-model-cancel-${entryId}-${soc}`)).toBeVisible({ timeout: 5_000 });
  const downloadId = await page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());
  await page.evaluate(
    ({ id, soc, hex }) =>
      window.__pidroidLocalModelMock.setSha256(`/mock/downloads-root/models/${id}/${soc}/model.litertlm`, hex),
    { id: entryId, soc, hex: sha256Hex },
  );
  await page.evaluate(
    ({ id, soc, downloadId }) =>
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: `/mock/downloads-root/models/${id}/${soc}/model.litertlm`,
      }),
    { id: entryId, soc, downloadId },
  );
  await expect(page.getByTestId(`local-model-delete-${entryId}-${soc}`)).toBeVisible({ timeout: 5_000 });
}

/** Drives the real Active Model picker to select pidroid-local's gemma
 * entry, then Save (which sends `set_model`) — same pattern as
 * local-model-journey.spec.ts's `selectLocalModelInPicker`, against this
 * spec's real-catalog fixture instead of that spec's PIDROID_E2E-only one. */
async function selectGemmaInPicker(page: Page): Promise<void> {
  const providerSelect = page.locator("#settings-provider");
  await expect(providerSelect).toBeVisible({ timeout: 10_000 });
  await providerSelect.selectOption(LOCAL_LLM_PROVIDER_ID);

  const modelSelect = page.locator("#settings-model");
  const optionValues = await modelSelect
    .locator("option")
    .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
  expect(optionValues).toContain(GEMMA_ID);
  await modelSelect.selectOption(GEMMA_ID);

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

/** The `modelPath` argument of the most recently recorded
 * `plugin:local-llm|load_model` invoke call — the exact call the real worker
 * extension (`src/extensions-default/local-model-provider.ts`'s
 * `ensureModelLoaded`) makes right before generating, so this is what proves
 * the worker actually loaded the slot last selected in Settings — not just
 * that the Settings UI's own state looks right. */
async function getLastLoadModelPath(page: Page): Promise<string> {
  return page.evaluate(() => {
    const calls = (window.__pidroidTauriCalls as { cmd: string; args: { modelPath?: string } }[]).filter(
      (c) => c.cmd === "plugin:local-llm|load_model",
    );
    const last = calls.at(-1);
    if (!last?.args.modelPath) throw new Error("no plugin:local-llm|load_model call recorded yet");
    return last.args.modelPath;
  });
}

async function countStartDownloadCalls(page: Page): Promise<number> {
  return page.evaluate(
    () =>
      (window.__pidroidTauriCalls as { cmd: string }[]).filter((c) => c.cmd === "plugin:file-downloader|start_download")
        .length,
  );
}

test.describe("Settings — Local model: per-SoC hardware-optimized build toggle", () => {
  test("hardware-optimized toggle selects the Tensor build on a Pixel and reverts", async ({ page }) => {
    await seedDeviceSoc(page, PIXEL_SOC);
    await openLocalModelSettings(page);

    // Default state: OFF, portable build shown for gemma.
    await expect(page.getByTestId("prefer-hw-models")).not.toBeChecked();
    await expect(page.getByTestId(`model-build-${GEMMA_ID}`)).toContainText("portable");

    // Toggle ON: the checkbox is bound to app state that only flips once the
    // `setPreferHardwareAcceleratedModels` Pi RPC round-trip resolves (see
    // LocalModelSection.tsx's `handlePreferHardwareToggle`) — a real
    // click-then-await-render gap that `locator.check()`'s single
    // click-then-immediately-verify assertion doesn't tolerate. `.click()` +
    // a polling `toBeChecked()` does.
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).toBeChecked({ timeout: 5_000 });
    await expect(page.getByTestId(`model-build-${GEMMA_ID}`)).toHaveText(/Tensor G5/);

    // Downloading now requests the Tensor variant's URL, not the portable
    // one. Since Task 4 (per-variant rendering), both the portable AND the
    // Tensor slot render their OWN Download row for this device/entry pair
    // (candidateSlots always includes the hardware-preferred slot once the
    // device resolves a real vendor match, independent of the current
    // preferHardware setting) — click the Tensor row's own Download button
    // specifically, not a single shared one.
    await page.getByTestId(`local-model-download-${GEMMA_ID}-google-tensor-g5`).click();
    await expect(page.getByTestId(`local-model-cancel-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 5_000 });
    const startCalls = await page.evaluate(() =>
      (window.__pidroidTauriCalls as { cmd: string; args: { url?: string } }[]).filter(
        (c) => c.cmd === "plugin:file-downloader|start_download",
      ),
    );
    expect(startCalls.at(-1)?.args.url).toBe(GEMMA_TENSOR_URL);

    // Cancel the in-flight download before toggling back off — nothing has
    // verified/reached "ready" yet, so this keeps the row idle and stays
    // clear of the (separately-tested) toggle-triggered re-download path.
    await page.getByTestId(`local-model-cancel-${GEMMA_ID}-google-tensor-g5`).click();
    await expect(page.getByTestId(`local-model-download-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 5_000 });

    // Toggle OFF: reverts to the portable build.
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).not.toBeChecked({ timeout: 5_000 });
    await expect(page.getByTestId(`model-build-${GEMMA_ID}`)).toContainText("portable");
  });

  test("switching back to a previously-downloaded variant is instant — no second download", async ({ page }) => {
    await seedDeviceSoc(page, PIXEL_SOC);
    await openLocalModelSettings(page);
    // Wait for the Tensor row to actually render before doing anything else
    // — see the "chat loads the variant last selected in Settings" test's
    // comment for why this matters once a slot with something already
    // downloaded (portable, below) can trigger fix #1's auto-download on
    // toggle: without this wait, whether that auto-download fires would
    // depend on whether `getDeviceSoc()`'s async boot fetch has resolved
    // yet, which is a race this test must not depend on.
    await expect(page.getByTestId(`local-model-download-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 10_000 });

    // Download portable first (setting starts OFF). Both the portable AND
    // Tensor slots render their own row for this device/entry pair from the
    // start (see the previous test's comment) — target the portable row's
    // own Download button specifically.
    await page.getByTestId(`local-model-download-${GEMMA_ID}-portable`).click();
    await page.evaluate((id) => {
      const downloadId = window.__pidroidLocalModelMock.getLastDownloadId();
      window.__pidroidLocalModelMock.setSha256(
        `/mock/downloads-root/models/${id}/portable/model.litertlm`,
        "181938105e0eefd105961417e8da75903eacda102c4fce9ce90f50b97139a63c",
      );
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: `/mock/downloads-root/models/${id}/portable/model.litertlm`,
      });
    }, GEMMA_ID);
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}-portable`)).toBeVisible({ timeout: 5_000 });

    // Toggle ON. Portable is already downloaded, so fix #1 auto-starts the
    // Tensor download for us — there's no separate Download button left to
    // click for it (see `completeAutoStartedDownload`'s doc comment).
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).toBeChecked({ timeout: 5_000 });
    await expect(page.getByTestId(`local-model-cancel-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 5_000 });
    await page.evaluate((id) => {
      const downloadId = window.__pidroidLocalModelMock.getLastDownloadId();
      window.__pidroidLocalModelMock.setSha256(
        `/mock/downloads-root/models/${id}/google-tensor-g5/model.litertlm`,
        "af1082986639ecde7db95d91be6fe54f8b6b458104734c5bafc204e69d6852dc",
      );
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: `/mock/downloads-root/models/${id}/google-tensor-g5/model.litertlm`,
      });
    }, GEMMA_ID);
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 5_000 });

    const callsBeforeSwitch = await page.evaluate(
      () => (window.__pidroidTauriCalls as { cmd: string }[]).filter((c) => c.cmd === "plugin:file-downloader|start_download").length,
    );

    // Toggle OFF: back to portable, which is ALREADY downloaded+verified —
    // must not start a third download. Both rows' delete buttons stay
    // visible throughout (each slot's ready state is independent) — check
    // the portable row specifically, the one whose readiness this assertion
    // is actually about.
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).not.toBeChecked({ timeout: 5_000 });
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}-portable`)).toBeVisible({ timeout: 5_000 });

    const callsAfterSwitch = await page.evaluate(
      () => (window.__pidroidTauriCalls as { cmd: string }[]).filter((c) => c.cmd === "plugin:file-downloader|start_download").length,
    );
    expect(callsAfterSwitch).toBe(callsBeforeSwitch);
  });

  test("each variant has its own delete control — deleting one leaves the other ready", async ({ page }) => {
    await seedDeviceSoc(page, PIXEL_SOC);
    await openLocalModelSettings(page);
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).toBeChecked({ timeout: 5_000 });

    // Download portable.
    await page.getByTestId(`local-model-download-${GEMMA_ID}-portable`).click();
    await page.evaluate((id) => {
      const downloadId = window.__pidroidLocalModelMock.getLastDownloadId();
      window.__pidroidLocalModelMock.setSha256(
        `/mock/downloads-root/models/${id}/portable/model.litertlm`,
        "181938105e0eefd105961417e8da75903eacda102c4fce9ce90f50b97139a63c",
      );
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: `/mock/downloads-root/models/${id}/portable/model.litertlm`,
      });
    }, GEMMA_ID);
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}-portable`)).toBeVisible({ timeout: 5_000 });

    // Download the Tensor variant.
    await page.getByTestId(`local-model-download-${GEMMA_ID}-google-tensor-g5`).click();
    await page.evaluate((id) => {
      const downloadId = window.__pidroidLocalModelMock.getLastDownloadId();
      window.__pidroidLocalModelMock.setSha256(
        `/mock/downloads-root/models/${id}/google-tensor-g5/model.litertlm`,
        "af1082986639ecde7db95d91be6fe54f8b6b458104734c5bafc204e69d6852dc",
      );
      window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, {
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: `/mock/downloads-root/models/${id}/google-tensor-g5/model.litertlm`,
      });
    }, GEMMA_ID);
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 5_000 });

    // Delete only the Tensor variant.
    await page.getByTestId(`local-model-delete-${GEMMA_ID}-google-tensor-g5`).click();
    await expect(page.getByTestId(`local-model-download-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 5_000 });

    // Portable is untouched.
    await expect(page.getByTestId(`local-model-delete-${GEMMA_ID}-portable`)).toBeVisible();
  });

  test("startup sweep removes a download whose catalog entry no longer exists", async ({ page }) => {
    await page.addInitScript(() => {
      window.__pidroidLocalModelMock.seedListDownloads([
        {
          downloadId: 4242,
          status: "complete",
          bytesDownloaded: 1,
          totalBytes: 1,
          absolutePath: "/mock/downloads-root/models/some-removed-model/portable/model.litertlm",
        },
      ]);
    });
    await openLocalModelSettings(page);

    await expect
      .poll(async () =>
        page.evaluate(() => (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).some(
          (c) => c.cmd === "plugin:file-downloader|remove_download" && c.args.downloadId === 4242,
        )),
        { timeout: 5_000 },
      )
      .toBe(true);
  });

  test("startup sweep removes a pre-migration fixed-path download (no soc segment)", async ({ page }) => {
    await page.addInitScript((id) => {
      window.__pidroidLocalModelMock.seedListDownloads([
        {
          downloadId: 4243,
          status: "complete",
          bytesDownloaded: 1,
          totalBytes: 1,
          absolutePath: `/mock/downloads-root/models/${id}/model.litertlm`,
        },
      ]);
    }, GEMMA_ID);
    await openLocalModelSettings(page);

    await expect
      .poll(async () =>
        page.evaluate(() => (window.__pidroidTauriCalls as { cmd: string; args: { downloadId?: number } }[]).some(
          (c) => c.cmd === "plugin:file-downloader|remove_download" && c.args.downloadId === 4243,
        )),
        { timeout: 5_000 },
      )
      .toBe(true);
  });

  test("startup sweep removes stale onDisk/activeDownload localStorage keys with no matching download row (fix #7)", async ({
    page,
  }) => {
    const STALE_ID = "some-removed-model";
    const BOGUS_SOC = "bogus-vendor-soc9000";
    // Seed directly into localStorage BEFORE the app boots — no matching
    // listDownloads() row exists for any of these, so this proves the
    // localStorage scan is genuinely independent of findOrphanedDownloads'
    // row-driven pass (see LocalModelSection.tsx's `sweepStaleLocalStorageSlots`).
    await page.addInitScript(
      ({ staleId, bogusSoc, gemmaId }) => {
        // Stale: catalog entry no longer exists at all.
        localStorage.setItem(`pidroid:localModel:onDisk:${staleId}:portable`, JSON.stringify({ downloadedSha256: "a".repeat(64) }));
        localStorage.setItem(`pidroid:localModel:activeDownload:${staleId}:portable`, "999");
        // Stale: entry exists, but this soc is not "portable" or a
        // currently-pinned variant of it.
        localStorage.setItem(`pidroid:localModel:onDisk:${gemmaId}:${bogusSoc}`, JSON.stringify({ downloadedSha256: "b".repeat(64) }));
        // Valid — must survive the sweep.
        localStorage.setItem(`pidroid:localModel:onDisk:${gemmaId}:portable`, JSON.stringify({ downloadedSha256: "c".repeat(64) }));
        // verified:* is keyed by entryId:sha256, not entryId:soc — spec says
        // deliberately untouched even for an unknown entry id (a stale
        // verified flag is harmless).
        localStorage.setItem(`pidroid:localModel:verified:${staleId}:${"d".repeat(64)}`, JSON.stringify({ absolutePath: "/mock/x" }));
      },
      { staleId: STALE_ID, bogusSoc: BOGUS_SOC, gemmaId: GEMMA_ID },
    );
    await openLocalModelSettings(page);

    await expect
      .poll(
        () => page.evaluate((staleId) => localStorage.getItem(`pidroid:localModel:onDisk:${staleId}:portable`), STALE_ID),
        { timeout: 5_000 },
      )
      .toBeNull();

    const remaining = await page.evaluate(
      ({ staleId, bogusSoc, gemmaId }) => ({
        staleActiveDownload: localStorage.getItem(`pidroid:localModel:activeDownload:${staleId}:portable`),
        bogusSocOnDisk: localStorage.getItem(`pidroid:localModel:onDisk:${gemmaId}:${bogusSoc}`),
        validOnDisk: localStorage.getItem(`pidroid:localModel:onDisk:${gemmaId}:portable`),
        staleVerified: localStorage.getItem(`pidroid:localModel:verified:${staleId}:${"d".repeat(64)}`),
      }),
      { staleId: STALE_ID, bogusSoc: BOGUS_SOC, gemmaId: GEMMA_ID },
    );
    expect(remaining.staleActiveDownload, "stale activeDownload key must be removed").toBeNull();
    expect(remaining.bogusSocOnDisk, "onDisk key for an invalid soc must be removed").toBeNull();
    expect(remaining.validOnDisk, "onDisk key for a valid slot must survive the sweep").not.toBeNull();
    expect(remaining.staleVerified, "verified:* keys are deliberately untouched by this sweep").not.toBeNull();
  });

  test("chat loads the variant last selected in Settings, not just what the UI shows (fix #2)", async ({ page }) => {
    await seedDeviceSoc(page, PIXEL_SOC);
    await openLocalModelSettings(page);
    // Wait for the Tensor row to actually render before doing anything else
    // — `getDeviceSoc()` resolves asynchronously during boot, and
    // `handlePreferHardwareToggle` snapshots `deviceSoc` at CLICK time (not
    // reactively), so toggling before this settles would silently resolve
    // "portable" for every entry regardless of the seeded SoC.
    await expect(page.getByTestId(`local-model-download-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 10_000 });

    // Download portable first (setting starts OFF).
    await downloadAndVerifySlot(page, GEMMA_ID, "portable", GEMMA_PORTABLE_SHA256);

    // Toggle ON — fix #1 makes this auto-start the Tensor download (the
    // portable slot is already downloaded, so the entry counts as
    // "already engaged with"), so there's no separate Download button left
    // to click for it; complete the auto-started download instead.
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).toBeChecked({ timeout: 5_000 });
    await completeAutoStartedDownload(page, GEMMA_ID, "google-tensor-g5", GEMMA_TENSOR_SHA256);

    // Select pidroid-local's gemma entry as the active model.
    await selectGemmaInPicker(page);

    // Send a chat message — the worker's ensureModelLoaded resolves
    // selectArtifact(entry, deviceSoc, preferHardware=true) and must
    // load_model the Tensor slot, since that's what Settings last selected.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("hello from the tensor build");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(1);
    await expect.poll(() => getLastLoadModelPath(page), { timeout: 5_000 }).toMatch(/\/google-tensor-g5\/model\.litertlm$/);

    await emitGenerateEvent(page, 0, { type: "text_delta", text: "hi" });
    await emitGenerateEvent(page, 0, { type: "done" });
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });

    // Toggle back to portable in Settings — already downloaded+verified, so
    // this is the instant-switch path (no redownload).
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.getByTestId(`local-model-row-${GEMMA_ID}`)).toBeVisible({ timeout: 10_000 });
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).not.toBeChecked({ timeout: 5_000 });

    // Send another chat message — the worker must now load_model the
    // portable slot instead, proving it re-resolves the CURRENT Settings
    // selection on every turn rather than caching the first one.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");
    const textarea2 = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea2.fill("hello from the portable build");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(2);
    await expect.poll(() => getLastLoadModelPath(page), { timeout: 5_000 }).toMatch(/\/portable\/model\.litertlm$/);

    await emitGenerateEvent(page, 1, { type: "text_delta", text: "hi again" });
    await emitGenerateEvent(page, 1, { type: "done" });
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(textarea2).toBeEnabled({ timeout: 5_000 });
  });

  test("toggling ON to a variant that has never been downloaded starts a fresh download automatically (fix #1)", async ({
    page,
  }) => {
    await seedDeviceSoc(page, PIXEL_SOC);
    await openLocalModelSettings(page);
    // See the "chat loads the variant last selected in Settings" test's
    // comment above for why this wait is required before any toggle.
    await expect(page.getByTestId(`local-model-download-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 10_000 });

    // Download+verify portable only — the Tensor slot is never downloaded.
    await downloadAndVerifySlot(page, GEMMA_ID, "portable", GEMMA_PORTABLE_SHA256);
    const startCallsBeforeToggle = await countStartDownloadCalls(page);

    // Toggle ON. Before fix #1, `needsRedownload(null, preferred)` is
    // `false` BY DESIGN (see local-model-download-selection.ts's doc
    // comment — `null` means "nothing downloaded yet", not "stale"), so the
    // toggle loop's `if (!needsRedownload(...)) continue;` silently skipped
    // this never-downloaded slot and no download ever started. The fix
    // starts a fresh download automatically instead.
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).toBeChecked({ timeout: 5_000 });

    // The Tensor row shows a Cancel button (i.e. a download is actually in
    // flight), and the newest start_download call requested the Tensor
    // variant's own URL.
    await expect(page.getByTestId(`local-model-cancel-${GEMMA_ID}-google-tensor-g5`)).toBeVisible({ timeout: 5_000 });
    const startCallsAfterToggle = await countStartDownloadCalls(page);
    expect(startCallsAfterToggle).toBe(startCallsBeforeToggle + 1);
    const startCalls = await page.evaluate(() =>
      (window.__pidroidTauriCalls as { cmd: string; args: { url?: string } }[]).filter(
        (c) => c.cmd === "plugin:file-downloader|start_download",
      ),
    );
    expect(startCalls.at(-1)?.args.url).toBe(GEMMA_TENSOR_URL);
  });
});
