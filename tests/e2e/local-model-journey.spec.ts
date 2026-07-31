/**
 * Journey: Settings local-model setup -> model selection -> Chat usage.
 *
 * Acceptance criterion for the whole local-LLM feature's UI integration
 * (Task 11 of docs/superpowers/plans/2026-07-24-local-llm-litert.md): a user
 * downloads+verifies an on-device model in Settings, selects it in the Active
 * Model picker, sends a chat message that streams through the REAL
 * `pidroid-local` provider (`src/extensions-default/local-model-provider.ts`)
 * end to end — worker extension registration -> `list_models` -> `set_model`
 * -> `streamSimple` -> `plugin:local-llm|generate` — and a tool call
 * round-trips through the real registered `todo` tool. Runs against the same
 * "chromium-local-model" Playwright project/dev server (PIDROID_E2E=1 baked
 * catalog, PIDROID_MOCK_LLM=1) that tests/e2e/local-model-settings.spec.ts
 * (Task 10) uses — see playwright.config.ts's LOCAL_MODEL_PORT comment.
 *
 * Reused infrastructure (do not duplicate):
 *   - Task 10's Settings download/verify flow and
 *     window.__pidroidLocalModelMock scripting (tests/e2e/fixtures/tauri-mock.ts).
 *   - catalog.ts's PIDROID_E2E-gated E2E_TEST_AUTHORED_MODELS/E2E_TEST_CATALOG_DATA
 *     override — same qwen3-0.6b id/fileName/sha256/size constants as
 *     local-model-settings.spec.ts (hand-kept in sync; see that spec's module
 *     doc comment for why there's no shared import between this Node-side
 *     file and the Vite-processed browser bundle).
 *
 * New infrastructure added for this spec (tauri-mock.ts):
 *   plugin:local-llm|load_model  — always succeeds with a canned backend.
 *   plugin:local-llm|generate    — scriptable per-call via
 *     window.__pidroidLocalModelMock.emitGenerateEvent(callIndex, event); the
 *     invoke() promise resolves immediately (mirroring the real Kotlin host,
 *     which resolves as soon as the decode coroutine is LAUNCHED — see
 *     LocalLlmPlugin.kt's `generate` KDoc), and the stream is terminated by
 *     emitting a "done"/"error" event for that call. Each call's request
 *     payload is recorded (getGenerateCalls()) so the tool round-trip step
 *     can assert the SECOND call's messages carry the toolResult produced by
 *     the FIRST call's tool_call.
 *
 * LOAD-BEARING PROPERTY VERIFIED BY THIS SPEC: PIDROID_MOCK_LLM=1 is set on
 * this dev server (same as every other E2E project — see
 * playwright.config.ts's webServer commands) and swaps the worker's
 * `./llm-fetch` import for the SSE-mock in src/stubs/llm-fetch-mock.ts. The
 * pidroid-local provider's `streamSimple` never calls llm-fetch at all — it
 * drives `plugin:local-llm|generate` directly via the injected `invoke` (see
 * local-model-provider.ts's top doc comment, "Hand-rolled invoke() calls, not
 * the guest-js exports"). This spec proves that in practice: every assistant
 * reply below comes from a scripted `plugin:local-llm|generate` response, not
 * from llm-fetch-mock.ts's echo/tool-use responder, despite the mock-LLM flag
 * being active for the whole run. If the mock-LLM path DID leak into the
 * pidroid-local turns, the assistant text would read "Hello! You said: ..."
 * (llm-fetch-mock.ts's echo format, see other journeys' assertions) instead
 * of this spec's own scripted strings — it never does.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";
import type { LlmEvent } from "@pidroid/plugin-local-llm";

// Keep in sync with src/local-llm/catalog.ts's E2E_TEST_AUTHORED_MODELS /
// E2E_TEST_CATALOG_DATA (PIDROID_E2E-gated override) — same constants
// local-model-settings.spec.ts uses.
const QWEN_0_6B_ID = "qwen3-0.6b";
// On-disk filename every VARIANT normalizes to — `modelRelativePath(entry, soc)`
// in src/local-llm/catalog.ts returns `models/<id>/<soc>/model.litertlm`
// (fix round 2, whole-branch review finding #9 — per-slot variant coexistence
// design, docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md
// — each variant gets its own soc-segmented folder, so a device can keep the
// portable AND a hardware-optimized build downloaded at once). Not the
// remote source filename.
const MODEL_ON_DISK_FILENAME = "model.litertlm";
const QWEN_0_6B_SIZE_BYTES = 600_000_000;
const QWEN_0_6B_SHA256 = "111111111111111111111111111111111111111111111111111111111111111a";

// Registered provider id — src/extensions-default/local-model-provider.ts's LOCAL_LLM_PROVIDER_ID.
const LOCAL_LLM_PROVIDER_ID = "pidroid-local";

// tauri-mock.ts's mockDownloadsRoot default.
const DOWNLOADS_ROOT = "/mock/downloads-root";
// "portable" — qwen3-0.6b has no hardware variants, so `selectArtifact`
// always resolves it to the portable slot regardless of the
// `preferHardwareAcceleratedModels` setting (see `candidateSlots`).
const QWEN_0_6B_PATH = `${DOWNLOADS_ROOT}/models/${QWEN_0_6B_ID}/portable/${MODEL_ON_DISK_FILENAME}`;

/** Placeholder text on the main editor textarea. */
const EDITOR_PLACEHOLDER = /Type a message/;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Navigates to the app, waits for worker boot, and opens Settings. */
async function openSettings(page: Page): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByTestId(`local-model-row-${QWEN_0_6B_ID}`)).toBeVisible({ timeout: 10_000 });
}

/**
 * Step 1: download + verify qwen3-0.6b to READY, reusing Task 10's scripted
 * download-mock flow (see local-model-settings.spec.ts's "happy path" test
 * for the original of this sequence).
 */
async function downloadAndVerify(page: Page): Promise<void> {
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

  // Ready: Delete button visible, no corruption notice.
  await expect(page.getByTestId(`local-model-delete-${QWEN_0_6B_ID}-portable`)).toBeVisible({ timeout: 5_000 });
  await expect(page.getByTestId(`local-model-notice-${QWEN_0_6B_ID}-portable`)).toHaveCount(0);
}

/**
 * Step 2: drive the real Active Model picker to select pidroid-local's
 * qwen3-0.6b, then Save (which sends `set_model`).
 */
async function selectLocalModelInPicker(page: Page): Promise<void> {
  const providerSelect = page.locator("#settings-provider");
  await expect(providerSelect).toBeVisible({ timeout: 10_000 });
  await providerSelect.selectOption(LOCAL_LLM_PROVIDER_ID);

  // Proves the worker's extension host actually registered pidroid-local's
  // models end to end (loadExtensionsAsync -> pi.registerProvider ->
  // ModelRegistry.getAll() -> list_models RPC -> this dropdown's options),
  // not just that the catalog constant contains the id.
  const modelSelect = page.locator("#settings-model");
  const optionValues = await modelSelect
    .locator("option")
    .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
  expect(optionValues).toContain(QWEN_0_6B_ID);
  await modelSelect.selectOption(QWEN_0_6B_ID);

  // Two accessibly-named "Save" buttons render on this server:
  // LocalModelSection's own HF-token "Save" (data-testid
  // local-model-hf-token-save — rendered because this project's E2E catalog
  // includes a requiresHfToken entry, see local-model-settings.spec.ts's
  // module doc comment) and the Active Model section's Save button, which
  // actually calls SettingsView's handleSave()/sends set_model. Targeted by
  // its own data-testid ("settings-save", added to SettingsView.tsx) rather
  // than disambiguating by accessible name/DOM order, so this doesn't break
  // if the two sections' JSX order ever changes.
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

// ---------------------------------------------------------------------------
// The journey
// ---------------------------------------------------------------------------

test.describe("local-model journey: Settings setup -> model selection -> chat", () => {
  test("download+select pidroid-local, chat streams through the mocked on-device engine, a tool call round-trips, and the selection survives a Chat/Settings round-trip", async ({
    page,
  }) => {
    // ── Step 1: Settings — download + verify a pinned fixture model ──────
    await openSettings(page);
    await downloadAndVerify(page);

    // ── Step 2: Model picker — select pidroid-local's qwen3-0.6b ─────────
    await selectLocalModelInPicker(page);

    // ── Step 3: Chat — send a message; the mock streams text_delta events ─
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("Hello from the on-device journey");
    await page.getByRole("button", { name: "Send" }).click();

    await expect(page.locator(".msg-user").first()).toContainText("Hello from the on-device journey");
    await expect(page.locator(".working-indicator")).toBeAttached({ timeout: 5_000 });

    // The provider's streamSimple has reached the mocked generate() — this is
    // the exact call the mock-LLM-doesn't-leak-in property above depends on.
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(1);

    // Incrementally: assert the FIRST delta renders before the second arrives.
    await emitGenerateEvent(page, 0, { type: "text_delta", text: "Hello" });
    await expect(page.locator(".msg-assistant").last()).toContainText("Hello");
    await expect(page.locator(".msg-assistant").last()).not.toContainText("on-device engine");

    // ...then fully: the second delta completes the sentence.
    await emitGenerateEvent(page, 0, { type: "text_delta", text: " from the on-device engine" });
    await expect(page.locator(".msg-assistant").last()).toContainText("Hello from the on-device engine");

    await emitGenerateEvent(page, 0, { type: "done" });
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(page.locator(".working-indicator")).not.toBeAttached({ timeout: 5_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });

    // ── Step 4: Tool-call round trip — the real registered `todo` tool ───
    await textarea.fill("please track a todo for me");
    await page.getByRole("button", { name: "Send" }).click();
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(2);

    const toolCallId = "e2e-local-llm-toolcall-1";
    await emitGenerateEvent(page, 1, {
      type: "tool_call",
      id: toolCallId,
      name: "todo",
      argsJson: JSON.stringify({ action: "add", text: "Buy milk" }),
    });
    await emitGenerateEvent(page, 1, { type: "done" });

    // The todo tool actually executed through the real production dispatch
    // path (same assertions default-extensions-journey.spec.ts uses for the
    // mock-LLM MOCK_TOOL_USE sentinel path) — the checklist widget updates
    // above the editor, and a tool-call block appears in the message list.
    await expect(page.locator(".widget-row").filter({ hasText: "Buy milk" })).toBeVisible({ timeout: 15_000 });
    await expect(page.locator(".msg-tool-call").filter({ hasText: "todo" }).first()).toBeVisible({
      timeout: 15_000,
    });

    // The agent loop settled the first done as stopReason "toolUse" and
    // issued a SECOND generate() call whose request carries the toolResult
    // message produced by that real tool execution.
    await expect.poll(() => getGenerateCallCount(page), { timeout: 10_000 }).toBe(3);
    const calls = await page.evaluate(() => window.__pidroidLocalModelMock.getGenerateCalls());
    const secondCall = calls[2];
    const toolResultMessage = secondCall.messages.find(
      (m) => m.role === "toolResult" && m.toolCallId === toolCallId,
    );
    expect(toolResultMessage, "second generate() call must carry the toolResult message").toBeTruthy();
    expect(toolResultMessage?.toolName).toBe("todo");
    // The todo tool's real execute() returns "Added todo #<id>: Buy milk" —
    // see src/extensions-default/todo.ts's "add" case.
    expect(toolResultMessage?.resultJson).toContain("Buy milk");

    await emitGenerateEvent(page, 2, { type: "text_delta", text: "Added your todo." });
    await emitGenerateEvent(page, 2, { type: "done" });
    await expect(page.getByText(/Added your todo\./)).toBeVisible({ timeout: 10_000 });
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });

    // ── Step 5: unmount/remount rule — the selected local model persists ──
    // ChatView's Header does not yet surface the active model as text: `model`
    // is a hardcoded `undefined` in src/ui/ChatView.tsx (a documented TODO —
    // "model is not yet surfaced by a Pi RPC event") pending an upstream
    // model_changed-shaped event, so there is no header/footer DOM node
    // naming the active model to assert against today. The strongest
    // available equivalent — and the one this codebase's own
    // settings-chat-journey.spec.ts already established as the pattern for
    // exactly this property ("model selection survives Settings -> Chat ->
    // Settings round-trip") — is the Settings model picker: navigate away
    // from Chat (unmounting ChatView) to Settings (remounting SettingsView,
    // which re-fetches get_current_settings on mount) and assert the
    // persisted provider/model selection reloads correctly.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await expect(page.locator("#settings-provider")).toHaveValue(LOCAL_LLM_PROVIDER_ID, { timeout: 5_000 });
    await expect(page.locator("#settings-model")).toHaveValue(QWEN_0_6B_ID, { timeout: 5_000 });
  });
});
