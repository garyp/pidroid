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
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";

// Keep in sync with src/local-llm/catalog-data.json's committed
// "gemma-4-e2b-it" record (the REAL catalog — see the module doc comment
// above for why this spec deliberately does not use catalog.ts's
// PIDROID_E2E-gated test override).
const GEMMA_ID = "gemma-4-e2b-it";
const GEMMA_TENSOR_URL =
  "https://huggingface.co/litert-community/gemma-4-E2B-it-litert-lm/resolve/main/gemma-4-E2B-it_Google_Tensor_G5.litertlm";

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

    // Toggle ON and download the Tensor variant too, via its own row.
    await page.getByTestId("prefer-hw-models").click();
    await expect(page.getByTestId("prefer-hw-models")).toBeChecked({ timeout: 5_000 });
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
});
