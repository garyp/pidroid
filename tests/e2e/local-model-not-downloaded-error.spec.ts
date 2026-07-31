/**
 * Regression coverage for undownloaded local models, two layers:
 *
 * 1. The Active Model picker now DISABLES the <option> for any pidroid-local
 *    catalog entry that isn't downloaded+verified yet (SettingsView.tsx,
 *    fed by LocalModelSection's onReadyModelIdsChange) — the entry stays
 *    VISIBLE (docs/architecture/local-llm.md: "unpinned/undownloaded models
 *    are visible but fail generation readably rather than being hidden") but
 *    can no longer be selected through the picker, closing off the most
 *    common way a user landed on this failure in the first place.
 *
 * 2. That's a picker-level guard, not a generation-level guarantee — the
 *    "Custom model ID" escape hatch bypasses the picker entirely (by design,
 *    for arbitrary/unlisted ids), and an already-selected model can still be
 *    deleted from disk later. So local-model-provider.ts's streamSimple must
 *    still fail READABLY when asked to generate against a model with no file
 *    on disk. Before that fix, it didn't: streamSimple settles the turn as
 *    message_start -> message_end with NO message_update in between (no text
 *    ever streams), and pi-rpc-server.ts's "message_end" handler dropped the
 *    error entirely — the chat showed an empty, silently-"completed"
 *    assistant bubble instead of the readable DOWNLOAD_FIRST_MESSAGE.
 *
 * Reuses the chromium-local-model project's PIDROID_E2E=1 catalog override
 * (see playwright.config.ts's LOCAL_MODEL_PORT comment and
 * src/local-llm/catalog.ts's E2E_TEST_AUTHORED_MODELS): "gemma-4-e2b-it" is
 * left unpinned there specifically to exercise the "not yet available" state,
 * without needing to script a real download/load_model failure.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";

// Keep in sync with src/local-llm/catalog.ts's E2E_TEST_AUTHORED_MODELS.
const QWEN_0_6B_ID = "qwen3-0.6b"; // pinned — used only to wait for the catalog row to render
const GEMMA_UNPINNED_ID = "gemma-4-e2b-it"; // left unpinned — never downloadable in this catalog

const LOCAL_LLM_PROVIDER_ID = "pidroid-local";
const EDITOR_PLACEHOLDER = /Type a message/;

async function openSettings(page: Page): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByTestId(`local-model-row-${QWEN_0_6B_ID}`)).toBeVisible({ timeout: 10_000 });
}

test.describe("local model not downloaded: picker disables it, chat still fails readably if reached anyway", () => {
  test("the undownloaded entry's option is disabled and labeled, but not hidden, in the Active Model picker", async ({
    page,
  }) => {
    await openSettings(page);

    const providerSelect = page.locator("#settings-provider");
    await expect(providerSelect).toBeVisible({ timeout: 10_000 });
    await providerSelect.selectOption(LOCAL_LLM_PROVIDER_ID);

    const gemmaOption = page.locator(`#settings-model option[value="${GEMMA_UNPINNED_ID}"]`);
    // Still visible/discoverable (docs/architecture/local-llm.md)...
    await expect(gemmaOption).toBeAttached();
    await expect(gemmaOption).toContainText("(not downloaded)");
    // ...but disabled, so a real user can't select it through the picker
    // (Playwright's own selectOption() would hang on actionability checks
    // against a disabled <option> — toBeDisabled() is the correct assertion
    // here, not attempting the select).
    await expect(gemmaOption).toBeDisabled();
  });

  test("sending a message to an undownloaded on-device model (via the Custom model ID escape hatch) shows DOWNLOAD_FIRST_MESSAGE, not an empty reply", async ({
    page,
  }) => {
    await openSettings(page);

    const providerSelect = page.locator("#settings-provider");
    await expect(providerSelect).toBeVisible({ timeout: 10_000 });
    await providerSelect.selectOption(LOCAL_LLM_PROVIDER_ID);

    // The picker itself now blocks selecting an undownloaded entry (see the
    // test above) — reach the same failure the way a real user still can:
    // typing the id directly via "Custom…", which deliberately bypasses the
    // ready-state gate for arbitrary/unlisted model ids.
    const modelSelect = page.locator("#settings-model");
    await modelSelect.selectOption("__custom__");
    await page.locator('input[placeholder="e.g. claude-opus-5"]').fill(GEMMA_UNPINNED_ID);

    await page.getByTestId("settings-save").click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Send a chat message — streamSimple's `!isPinned(entry)` guard fires
    // immediately, with no plugin:local-llm invoke at all.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("Hello?");
    await page.getByRole("button", { name: "Send" }).click();

    await expect(page.locator(".msg-user").first()).toContainText("Hello?");

    // The readable error renders in the assistant bubble...
    await expect(page.locator(".msg-assistant").last()).toContainText(
      "Download this model in Settings",
      { timeout: 10_000 },
    );
    // ...styled as an error (AssistantMessage's isError prop sets an inline
    // `color: var(--error)`, same assertion style as
    // tests/renderers/assistant-message.test.tsx's "adds error styling" test).
    const assistantColor = await page
      .locator(".msg-assistant")
      .last()
      .evaluate((el) => (el as HTMLElement).style.color);
    expect(assistantColor).toContain("var(--error)");

    // The turn actually settles — no stuck "thinking" indicator or disabled input.
    await expect(page.locator(".working-indicator")).not.toBeAttached({ timeout: 5_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
  });
});
