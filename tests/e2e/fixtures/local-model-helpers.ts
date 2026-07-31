/**
 * Shared setup helpers for the `pidroid-local` (on-device) provider E2E
 * specs that run under the "chromium-local-model" Playwright project (see
 * playwright.config.ts's LOCAL_MODEL_PORT comment).
 *
 * Extracted (not duplicated three times) so tests/e2e/local-model-session-journey.spec.ts,
 * tests/e2e/local-model-agent-settled.spec.ts, and
 * tests/e2e/local-model-multi-turn-chat.spec.ts — new specs that re-target
 * session-persistence-journey.spec.ts / session-lifecycle-journey.spec.ts /
 * agent-settled.spec.ts / core-chat-journey.spec.ts's behaviors onto the
 * pidroid-local seam — share one setup path instead of three copies.
 *
 * Deliberately a NEW file rather than an edit to
 * tests/e2e/local-model-journey.spec.ts: that spec is already reviewed and
 * its own helpers are test-local (not exported), so lifting them out would
 * touch a file with no need to change. Same constants/logic, kept in sync by
 * hand — see local-model-journey.spec.ts's own module doc comment for why
 * there's no shared import between this Node-side test code and the
 * Vite-processed catalog.ts override it mirrors.
 */
import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";
import type { LlmEvent } from "@pidroid/plugin-local-llm";

// Keep in sync with src/local-llm/catalog.ts's E2E_TEST_AUTHORED_MODELS /
// E2E_TEST_CATALOG_DATA (PIDROID_E2E-gated override) — same constants
// local-model-settings.spec.ts / local-model-journey.spec.ts use.
export const QWEN_0_6B_ID = "qwen3-0.6b";
// On-disk filename every VARIANT normalizes to — `modelRelativePath(entry, soc)`
// in src/local-llm/catalog.ts returns `models/<id>/<soc>/model.litertlm`
// (fix round 2, whole-branch review finding #9 — per-slot variant coexistence
// design). Not the remote source filename.
export const QWEN_0_6B_FILENAME = "model.litertlm";
export const QWEN_0_6B_SIZE_BYTES = 600_000_000;
export const QWEN_0_6B_SHA256 = "111111111111111111111111111111111111111111111111111111111111111a";

/** Registered provider id — src/extensions-default/local-model-provider.ts's LOCAL_LLM_PROVIDER_ID. */
export const LOCAL_LLM_PROVIDER_ID = "pidroid-local";

/** tauri-mock.ts's mockDownloadsRoot default. */
export const DOWNLOADS_ROOT = "/mock/downloads-root";
// "portable" — qwen3-0.6b has no hardware variants, so `selectArtifact`
// always resolves it to the portable slot regardless of the
// `preferHardwareAcceleratedModels` setting.
export const QWEN_0_6B_PATH = `${DOWNLOADS_ROOT}/models/${QWEN_0_6B_ID}/portable/${QWEN_0_6B_FILENAME}`;

/** Placeholder text on the main editor textarea. */
export const EDITOR_PLACEHOLDER = /Type a message/;

/** Navigates to the app, waits for worker boot, and opens Settings. */
export async function openSettings(page: Page): Promise<void> {
  await page.goto("/");
  await page.waitForFunction(
    () => {
      const root = document.getElementById("root");
      return !!root && !root.textContent?.includes("Booting agent");
    },
    null,
    { timeout: 15_000 },
  );
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByTestId(`local-model-row-${QWEN_0_6B_ID}`)).toBeVisible({ timeout: 10_000 });
}

/**
 * Download + verify qwen3-0.6b to READY — see local-model-journey.spec.ts's
 * `downloadAndVerify` (the original of this sequence, kept identical).
 */
export async function downloadAndVerify(page: Page): Promise<void> {
  await page.getByTestId(`local-model-download-${QWEN_0_6B_ID}-portable`).click();
  await expect(page.getByTestId(`local-model-cancel-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
  const downloadId = await page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());

  // Register the matching sha256 BEFORE the "complete" event fires —
  // verifyDownloadedFile calls sha256() as soon as it sees the event.
  await page.evaluate(
    ({ path, hex }) => window.__pidroidLocalModelMock.setSha256(path, hex),
    { path: QWEN_0_6B_PATH, hex: QWEN_0_6B_SHA256 },
  );
  await page.evaluate(
    ({ downloadId, event }) => window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, event),
    {
      downloadId,
      event: {
        status: "complete",
        bytesDownloaded: QWEN_0_6B_SIZE_BYTES,
        totalBytes: QWEN_0_6B_SIZE_BYTES,
        absolutePath: QWEN_0_6B_PATH,
      },
    },
  );

  await expect(page.getByTestId(`local-model-delete-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
  await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
}

/**
 * Drives the real Active Model picker to select pidroid-local's qwen3-0.6b,
 * then Save (which sends `set_model`) — see local-model-journey.spec.ts's
 * `selectLocalModelInPicker`.
 */
export async function selectLocalModelInPicker(page: Page): Promise<void> {
  const providerSelect = page.locator("#settings-provider");
  await expect(providerSelect).toBeVisible({ timeout: 10_000 });
  await providerSelect.selectOption(LOCAL_LLM_PROVIDER_ID);

  const modelSelect = page.locator("#settings-model");
  const optionValues = await modelSelect
    .locator("option")
    .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
  expect(optionValues).toContain(QWEN_0_6B_ID);
  await modelSelect.selectOption(QWEN_0_6B_ID);

  await page.getByTestId("settings-save").click();
  await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });
}

/**
 * Full setup: download+verify the pinned fixture model, select it as the
 * active provider/model, then land on the Chat tab ready to send a message.
 * Shared entry point for every new pidroid-local spec in this batch.
 */
export async function setupLocalModelActiveAndOpenChat(page: Page): Promise<void> {
  await openSettings(page);
  await downloadAndVerify(page);
  await selectLocalModelInPicker(page);
  await page.getByRole("button", { name: "Chat", exact: true }).click();
  await expect(page.locator("button.tab.active")).toHaveText("Chat");
}

export async function getGenerateCallCount(page: Page): Promise<number> {
  return page.evaluate(() => window.__pidroidLocalModelMock.getGenerateCallCount());
}

export async function emitGenerateEvent(page: Page, callIndex: number, event: LlmEvent): Promise<void> {
  await page.evaluate(
    ({ callIndex, event }) => window.__pidroidLocalModelMock.emitGenerateEvent(callIndex, event),
    { callIndex, event },
  );
}

/**
 * Count of `window.__pidroidTauriCalls` entries for a given Tauri command
 * since the last navigation (the array is reinitialized to `[]` inside
 * tauri-mock.ts's IIFE, which addInitScript re-runs on every page.goto/reload
 * — see tauri-mock.ts's top doc comment). Used to assert
 * `plugin:local-llm|load_model` is invoked again after a worker restart
 * (page.reload()), proving the lazy-reload path re-fires rather than
 * silently reusing a closure that no longer exists.
 */
export async function getTauriCallCount(page: Page, cmd: string): Promise<number> {
  return page.evaluate(
    (cmd) => window.__pidroidTauriCalls.filter((c) => c.cmd === cmd).length,
    cmd,
  );
}

/** Runs a single scripted local-provider turn to completion: send `text`,
 * wait for the callIndex-th generate() call, stream back `replyText`, and
 * wait for the stream to settle (editor re-enabled). */
export async function sendAndCompleteLocalTurn(
  page: Page,
  text: string,
  replyText: string,
  callIndex: number,
): Promise<void> {
  const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
  await textarea.fill(text);
  await page.getByRole("button", { name: "Send" }).click();
  await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(callIndex + 1);
  await emitGenerateEvent(page, callIndex, { type: "text_delta", text: replyText });
  await emitGenerateEvent(page, callIndex, { type: "done" });
  await expect(page.locator(".msg-assistant").last()).toContainText(replyText);
  await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
  await expect(textarea).toBeEnabled({ timeout: 5_000 });
}
