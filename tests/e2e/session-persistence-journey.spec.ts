/**
 * Journey: Session persistence across page reload
 *
 * A user interacts in a session, reloads the page, and expects to continue
 * where they left off. This verifies that OPFS-backed session storage is
 * durable and that the worker's session resume path works end-to-end.
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("session persistence journey", () => {
  test("messages are visible in Sessions list after page reload", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("persist me after reload");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: persist me after reload/)).toBeVisible({
      timeout: 10_000,
    });

    // Reload the page.
    await page.reload();
    await waitForWorkerBoot(page);

    // Sessions list should still show the session.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 10_000 });
  });

  test("settings persist across page reload — model selection", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Select claude-haiku-4-5.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await page.locator("#settings-model").selectOption("claude-haiku-4-5");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Reload and verify the model is still selected.
    await page.reload();
    await waitForWorkerBoot(page);
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await expect(page.locator("#settings-model")).toHaveValue("claude-haiku-4-5", {
      timeout: 5_000,
    });
  });

  test("settings persist across page reload — auto-compaction", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await page.locator("#auto-compaction").setChecked(true);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    await page.reload();
    await waitForWorkerBoot(page);
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#auto-compaction")).toBeChecked({ timeout: 5_000 });
  });

  test("settings persist across page reload — auto-retry", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await page.locator("#auto-retry").setChecked(true);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    await page.reload();
    await waitForWorkerBoot(page);
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#auto-retry")).toBeChecked({ timeout: 5_000 });
  });

  // The E2E Tauri mock's Stronghold store is sessionStorage-backed (see
  // fixtures/tauri-mock.ts), so it genuinely persists across a page.reload()
  // within a single test's browsing context — this exercises the same
  // credential-persistence surface as auth-model-restart-journey.spec.ts,
  // scoped down to just the credential (no model-selection half).
  test("API key saved before reload is still present after reload", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });

    const testKey = "sk-ant-e2e-persist-reload-key";
    await page.locator("input[type=password][data-provider=anthropic]").fill(testKey);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Reload.
    await page.reload();
    await waitForWorkerBoot(page);

    // Verify the key is still in AuthStorage.
    const stored = await page.evaluate(async () => {
      return await window.__pidroidTest!.getProviderApiKey("anthropic");
    });
    expect(stored).toBe(testKey);
  });

  test("session count is preserved after reload and increments on new session", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // Create first session.
    await textarea.fill("first session before reload");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: first session before reload/)).toBeVisible({
      timeout: 10_000,
    });

    // Create second session.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("second session before reload");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: second session before reload/)).toBeVisible({
      timeout: 10_000,
    });

    // Reload.
    await page.reload();
    await waitForWorkerBoot(page);

    // Both sessions should still be in the list.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 10_000 });

    // Create a third session after reload.
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("third session after reload");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: third session after reload/)).toBeVisible({
      timeout: 10_000,
    });

    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(3, { timeout: 5_000 });
  });

  test("chat still works normally after page reload with existing session", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // Pre-reload message.
    await textarea.fill("pre-reload message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: pre-reload message/)).toBeVisible({
      timeout: 10_000,
    });

    // Reload.
    await page.reload();
    await waitForWorkerBoot(page);

    // After reload we land on a fresh session (clean OPFS keeps the old
    // session data, but the active session may be reset). Verify we can send
    // a new message regardless.
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("post-reload message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: post-reload message/)).toBeVisible({
      timeout: 10_000,
    });
  });

  test("thinking level setting survives reload and sends correct level to worker", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Save thinking level = low.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    const thinkingSelect = page.locator("select").filter({
      has: page.locator("option[value='low']"),
    });
    await thinkingSelect.selectOption("low");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Reload and verify setting loaded.
    await page.reload();
    await waitForWorkerBoot(page);
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await expect(thinkingSelect).toHaveValue("low", { timeout: 5_000 });

    // Verify via getSettings test seam that the worker loaded the right level.
    const settings = await page.evaluate(async () => {
      return await window.__pidroidTest!.getSettings();
    });
    expect(settings.defaultThinkingLevel).toBe("low");
  });

  test("chat messages from the previous session are visible in the chat view after page reload", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // Send two messages so we have a real conversation history.
    await textarea.fill("first message before reload");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: first message before reload/)).toBeVisible({
      timeout: 10_000,
    });

    await textarea.fill("second message before reload");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: second message before reload/)).toBeVisible({
      timeout: 10_000,
    });

    // Reload and wait for the worker to boot.
    await page.reload();
    await waitForWorkerBoot(page);

    // Both messages must be visible in the chat view without any extra navigation.
    // This exercises the ChatView message-hydration path (get_messages on mount).
    // Use .msg-user / .msg-assistant selectors to avoid strict-mode violations
    // caused by the assistant echo containing the same text as the user bubble.
    await expect(page.locator(".msg-user").getByText("first message before reload")).toBeVisible({ timeout: 10_000 });
    await expect(page.locator(".msg-assistant").getByText(/Hello! You said: first message before reload/)).toBeVisible({
      timeout: 5_000,
    });
    await expect(page.locator(".msg-user").getByText("second message before reload")).toBeVisible({ timeout: 5_000 });
    await expect(page.locator(".msg-assistant").getByText(/Hello! You said: second message before reload/)).toBeVisible({
      timeout: 5_000,
    });
  });
});
