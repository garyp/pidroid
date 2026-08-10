/**
 * Journey: Settings model-picker choice of an on-device LLM RUNTIME (Task 9
 * of docs/superpowers/plans/2026-07-31-local-llm-llama-cpp.md) actually
 * drives which engine Chat's worker loads.
 *
 * Every shipping catalog entry is `runtime: "litert-lm"` (this feature ships
 * dormant — see src/local-llm/catalog.ts's `LocalLlmRuntime` doc comment),
 * so this journey deliberately runs against catalog.ts's `PIDROID_E2E`-gated
 * test override, not the real committed catalog — same "chromium-local-model"
 * project/dev server (PIDROID_E2E=1 baked catalog, PIDROID_MOCK_LLM=1) that
 * local-model-settings.spec.ts and local-model-journey.spec.ts use (see
 * playwright.config.ts's LOCAL_MODEL_PORT comment). The override now carries
 * one llama-cpp fixture (`llama-guard-7b-gguf`) alongside the existing
 * litert-lm ones — see catalog.ts's E2E_TEST_AUTHORED_MODELS doc comment for
 * why a synthetic fixture is required here and can never be a shipping
 * catalog entry.
 *
 * Acceptance criterion: this is the ONLY place in the suite that drives a
 * REAL chat turn against BOTH runtimes and asserts on the actual
 * `plugin:local-llm|load_model` call the worker's `ensureModelLoaded`
 * (src/extensions-default/local-model-provider.ts) makes — proving the
 * runtime dimension threads all the way from a Settings pick through to the
 * wire call, not just that the Settings UI's own state looks right. Mirrors
 * local-model-variant-journey.spec.ts's "chat loads the variant last selected
 * in Settings" test, generalized from "which SoC variant" to "which runtime
 * engine, with its own artifact filename (model.litertlm vs model.gguf)".
 *
 * Per AGENTS.md's journey-test policy, this was written and run RED (see the
 * report at .superpowers/sdd/2026-07-31-local-llm-llama-cpp/task-9-report.md
 * for the exact failing assertion) before LocalModelSection.tsx's runtime
 * badge/backend-label change and the catalog.ts fixture entry existed.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";
import type { LlmEvent } from "@pidroid/plugin-local-llm";

// Keep in sync with src/local-llm/catalog.ts's E2E_TEST_AUTHORED_MODELS /
// E2E_TEST_CATALOG_DATA (PIDROID_E2E-gated override) — no shared import
// between this Node-side spec and the Vite-processed browser bundle, same
// rationale every other local-model-* spec's doc comment gives.
const LITERT_LM_ID = "qwen3-0.6b";
const LITERT_LM_SIZE_BYTES = 600_000_000;
const LITERT_LM_SHA256 = "111111111111111111111111111111111111111111111111111111111111111a";

const LLAMA_CPP_ID = "llama-guard-7b-gguf";
const LLAMA_CPP_SIZE_BYTES = 700_000_000;
const LLAMA_CPP_SHA256 = "333333333333333333333333333333333333333333333333333333333333333c";

// Registered provider id — src/extensions-default/local-model-provider.ts's LOCAL_LLM_PROVIDER_ID.
const LOCAL_LLM_PROVIDER_ID = "pidroid-local";

// tauri-mock.ts's mockDownloadsRoot default.
const DOWNLOADS_ROOT = "/mock/downloads-root";

/** Placeholder text on the main editor textarea. */
const EDITOR_PLACEHOLDER = /Type a message/;

/** Both fixtures have no catalog variants, so `candidateSlots` always
 * resolves each to the single "portable" slot regardless of runtime — the
 * runtime dimension changes the FILE EXTENSION under that slot
 * (`artifactFileName`), never the slot itself. */
function expectedModelPath(id: string, onDiskFileName: string): string {
  return `${DOWNLOADS_ROOT}/models/${id}/portable/${onDiskFileName}`;
}

/** Navigates to the app, waits for worker boot, and opens the Settings view
 * where LocalModelSection lives (see src/ui/SettingsView.tsx). */
async function openSettings(page: Page): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByTestId(`local-model-row-${LITERT_LM_ID}`)).toBeVisible({ timeout: 10_000 });
}

/** One completed download, in `list_downloads()`'s wire shape — see
 * `seedCompletedDownloads` below for why the test collects these. */
interface CompletedDownloadRow {
  downloadId: number;
  status: "complete";
  bytesDownloaded: number;
  totalBytes: number;
  absolutePath: string;
}

/** Downloads + verifies one fixture's portable slot to "ready", reusing the
 * scripted download-mock flow every local-model-* spec shares (see
 * local-model-settings.spec.ts's "happy path" test for the original).
 * Returns the row this download resolved to, so the caller can re-seed
 * `list_downloads()` with it — see `seedCompletedDownloads`. */
async function downloadAndVerify(
  page: Page,
  id: string,
  onDiskFileName: string,
  sizeBytes: number,
  sha256Hex: string,
): Promise<CompletedDownloadRow> {
  const modelPath = expectedModelPath(id, onDiskFileName);
  await page.getByTestId(`local-model-download-${id}-portable`).click();
  await expect(page.getByTestId(`local-model-cancel-${id}-portable`)).toBeVisible({ timeout: 5_000 });
  const downloadId = await page.evaluate(() => window.__pidroidLocalModelMock.getLastDownloadId());

  // Register the matching sha256 BEFORE the "complete" event fires —
  // verifyDownloadedFile calls sha256() as soon as it sees the event.
  await page.evaluate(({ path, hex }) => window.__pidroidLocalModelMock.setSha256(path, hex), {
    path: modelPath,
    hex: sha256Hex,
  });
  await page.evaluate(
    ({ downloadId, event }) => window.__pidroidLocalModelMock.emitDownloadEvent(downloadId, event),
    { downloadId, event: { status: "complete", bytesDownloaded: sizeBytes, totalBytes: sizeBytes, absolutePath: modelPath } },
  );

  await expect(page.getByTestId(`local-model-delete-${id}-portable`)).toBeVisible({ timeout: 5_000 });
  await expect(page.getByTestId(`local-model-notice-${id}-portable`)).toHaveCount(0);
  return { downloadId, status: "complete", bytesDownloaded: sizeBytes, totalBytes: sizeBytes, absolutePath: modelPath };
}

/**
 * Re-seeds `plugin:file-downloader|list_downloads()`'s canned return value
 * with both fixtures' completed rows. Required because this journey
 * switches Settings -> Chat -> Settings (App.tsx conditionally renders
 * `tab === "settings" ? <SettingsView/> : ...`, so LocalModelSection
 * genuinely UNMOUNTS on every tab change — the property this journey exists
 * to cover, per AGENTS.md's "state that must survive a component
 * unmount/remount" journey trigger). On remount, LocalModelSection's boot()
 * effect re-derives "ready" from a fresh `listDownloads()` call, not from
 * any in-memory state — see that effect's doc comment. On a real device,
 * DownloadManager's own row for a just-completed download would already
 * reflect this; `window.__pidroidLocalModelMock`'s `list_downloads()` mock
 * only returns whatever was last explicitly seeded (see tauri-mock.ts), so
 * the test must seed it itself once both downloads finish — otherwise the
 * SECOND remount (back to Settings after the llama.cpp turn) would see an
 * empty `listDownloads()` result, both fixtures would revert to
 * "not downloaded", and the Active Model picker's `<option disabled>` would
 * block re-selecting either one, which is exactly the "option ... is not
 * enabled" failure this function's absence produced (see this file's own
 * git history / the task-9 report for the concrete symptom).
 */
async function seedCompletedDownloads(page: Page, rows: CompletedDownloadRow[]): Promise<void> {
  await page.evaluate((rows) => window.__pidroidLocalModelMock.seedListDownloads(rows), rows);
}

/** Drives the real Active Model picker to select pidroid-local's `modelId`,
 * then Save (which sends `set_model`) — same pattern as
 * local-model-journey.spec.ts's `selectLocalModelInPicker`. */
async function selectModelInPicker(page: Page, modelId: string): Promise<void> {
  const providerSelect = page.locator("#settings-provider");
  await expect(providerSelect).toBeVisible({ timeout: 10_000 });
  await providerSelect.selectOption(LOCAL_LLM_PROVIDER_ID);

  const modelSelect = page.locator("#settings-model");
  const optionValues = await modelSelect
    .locator("option")
    .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
  expect(optionValues).toContain(modelId);
  await modelSelect.selectOption(modelId);

  await page.getByTestId("settings-save").click();
  await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });
}

async function getGenerateCallCount(page: Page): Promise<number> {
  return page.evaluate(() => window.__pidroidLocalModelMock.getGenerateCallCount());
}

async function emitGenerateEvent(page: Page, callIndex: number, event: LlmEvent): Promise<void> {
  await page.evaluate(
    ({ callIndex, event }) => window.__pidroidLocalModelMock.emitGenerateEvent(callIndex, event),
    { callIndex, event },
  );
}

/** The most recently recorded `plugin:local-llm|load_model` invoke call's
 * `{ modelPath, runtime }` — the exact call the worker's real
 * `ensureModelLoaded` (local-model-provider.ts) makes right before
 * generating. This is what proves the RUNTIME selected in Settings is the
 * one the worker actually loaded — not just that the Settings UI's own state
 * looks right. Asserted with `toEqual` against the full pair (not a loose
 * `toContain`/`toMatchObject` on one field at a time) — AGENTS.md's
 * recorded-bug-shapes note for this branch: two separate reviews here proved
 * a wire-shape gap by deleting a required field and watching the suite stay
 * green, so a pinned exact-match assertion is required for a wire shape like
 * this one. */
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

test.describe("local-model runtime journey: Settings runtime choice -> Chat load_model call", () => {
  test("selecting the llama.cpp model loads a .gguf via runtime llama-cpp; switching back to litert-lm loads .litertlm via runtime litert-lm", async ({
    page,
  }) => {
    // ── Step 1: Settings — download + verify BOTH fixtures ───────────────
    await openSettings(page);
    const litertRow = await downloadAndVerify(page, LITERT_LM_ID, "model.litertlm", LITERT_LM_SIZE_BYTES, LITERT_LM_SHA256);
    const llamaCppRow = await downloadAndVerify(page, LLAMA_CPP_ID, "model.gguf", LLAMA_CPP_SIZE_BYTES, LLAMA_CPP_SHA256);
    // See seedCompletedDownloads' doc comment: without this, the Settings ->
    // Chat -> Settings round-trip below would lose both fixtures' "ready"
    // state on remount.
    await seedCompletedDownloads(page, [litertRow, llamaCppRow]);

    // ── Step 2: pick the llama.cpp model, then chat ───────────────────────
    await selectModelInPicker(page, LLAMA_CPP_ID);

    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("hello from the llama.cpp engine");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(1);

    // The worker loaded the llama.cpp fixture's .gguf artifact through the
    // llama-cpp runtime — not the litert-lm one.
    await expect
      .poll(() => getLastLoadModelCall(page), { timeout: 5_000 })
      .toEqual({ modelPath: expectedModelPath(LLAMA_CPP_ID, "model.gguf"), runtime: "llama-cpp" });

    await emitGenerateEvent(page, 0, { type: "text_delta", text: "hi from gguf" });
    await emitGenerateEvent(page, 0, { type: "done" });
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });

    // ── Step 3: switch back to litert-lm in Settings, then chat again ─────
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    // Wait for the litert-lm fixture's boot-time re-verification (remounted
    // LocalModelSection re-derives readiness from listDownloads()/sha256
    // asynchronously — see the module doc comment's boot() effect) to settle
    // back to "ready" — i.e. its Delete button, not just its row — BEFORE
    // trying to select it in the Active Model picker below. Without this,
    // the picker's <option disabled={!readyLocalModelIds.has(id)}> can still
    // be disabled on the split second after remount, racing selectOption.
    await expect(page.getByTestId(`local-model-delete-${LITERT_LM_ID}-portable`)).toBeVisible({ timeout: 10_000 });
    await selectModelInPicker(page, LITERT_LM_ID);

    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");
    const textarea2 = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea2.fill("hello from the litert-lm engine");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(2);

    // The worker now loaded the litert-lm fixture's .litertlm artifact
    // through the litert-lm runtime — proving the switch actually re-resolves
    // the runtime on every turn, not just the first one.
    await expect
      .poll(() => getLastLoadModelCall(page), { timeout: 5_000 })
      .toEqual({ modelPath: expectedModelPath(LITERT_LM_ID, "model.litertlm"), runtime: "litert-lm" });

    await emitGenerateEvent(page, 1, { type: "text_delta", text: "hi from litertlm" });
    await emitGenerateEvent(page, 1, { type: "done" });
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(textarea2).toBeEnabled({ timeout: 5_000 });
  });
});
