/**
 * Journey: auth + model selection survive a worker restart.
 *
 * A user sets a provider API key in Settings, the corresponding model
 * becomes selectable, they select it and save — then the worker restarts
 * (foreground-service re-host on Android; in this Playwright harness there
 * is no such seam, so a page.reload() is the equivalent: it tears down and
 * re-constructs the agent worker exactly like App.tsx's boot path, see
 * fixtures/setup.ts and session-persistence-journey.spec.ts for the same
 * convention). Both the stored credential and the selected model must
 * survive.
 *
 * Model selection persistence rides on OPFS-backed SettingsManager state,
 * which is browser-native and already durable across reload. Credential
 * persistence rides on the Tauri Stronghold mock in fixtures/tauri-mock.ts,
 * which is backed by sessionStorage (scoped to this test's own browsing
 * context) specifically so this journey can assert genuine persistence
 * rather than the mock silently re-seeding a default key on every
 * navigation — see the comment above `loadStrongholdStore` there.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

const TEST_KEY = "sk-ant-e2e-restart-journey-key-98765";
const TEST_MODEL = "claude-haiku-4-5";

test.describe("auth/model worker-restart journey", () => {
  test("provider API key and selected model both survive a worker restart", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // ── Set the API key and select a model ──────────────────────────────
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });

    await page.locator("input[type=password][data-provider=anthropic]").fill(TEST_KEY);
    await page.locator("#settings-model").selectOption(TEST_MODEL);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Sanity: both landed before we restart anything.
    const storedBefore = await page.evaluate(() => window.__pidroidTest!.getProviderApiKey("anthropic"));
    expect(storedBefore).toBe(TEST_KEY);
    await expect(page.locator("#settings-model")).toHaveValue(TEST_MODEL);

    // The model must actually be usable pre-restart: send a chat message and
    // see the mock LLM respond, proving the selection isn't merely a stale
    // DOM value.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("pre-restart message with new model");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(
      page.getByText(/Hello! You said: pre-restart message with new model/),
    ).toBeVisible({ timeout: 10_000 });

    // ── Restart the worker ──────────────────────────────────────────────
    // page.reload() tears down the Worker (App.tsx's cleanup path,
    // worker?.terminate()) and re-runs the full boot sequence, including a
    // fresh AuthStorage/ModelRuntime construction from CredentialStore — the
    // same worker-restart surface a real Android worker-restart or
    // foreground-service re-host exercises.
    await page.reload();
    await waitForWorkerBoot(page);

    // ── Assert both the credential and the model selection persisted ───
    const storedAfter = await page.evaluate(() => window.__pidroidTest!.getProviderApiKey("anthropic"));
    expect(storedAfter, "provider API key must survive a worker restart").toBe(TEST_KEY);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await expect(
      page.locator("#settings-model"),
      "selected model must survive a worker restart",
    ).toHaveValue(TEST_MODEL, { timeout: 10_000 });

    // The restored model must still be usable post-restart.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("post-restart message with restored model");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(
      page.getByText(/Hello! You said: post-restart message with restored model/),
    ).toBeVisible({ timeout: 10_000 });
  });
});
