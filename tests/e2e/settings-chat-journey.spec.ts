/**
 * Journey: Settings → Chat interaction
 *
 * A user changes settings (model, thinking level, auto-compaction, auto-retry),
 * then returns to Chat and interacts. Settings changes should affect subsequent
 * behavior. Settings should persist across page reloads.
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("settings → chat interaction journey", () => {
  test("user changes model in settings then sends a chat message", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Open Settings and switch to claude-haiku-4-5.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await page.locator("#settings-provider").selectOption("anthropic");
    await page.locator("#settings-model").selectOption("claude-haiku-4-5");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Navigate to Chat and send a message.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("model change test message");
    await page.getByRole("button", { name: "Send" }).click();

    // Mock LLM responds regardless of model — we verify the message round-trips.
    await expect(page.getByText(/Hello! You said: model change test message/)).toBeVisible({
      timeout: 10_000,
    });

    // Verify the selected model persists when we come back to Settings.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-model")).toHaveValue("claude-haiku-4-5", {
      timeout: 5_000,
    });
  });

  test("thinking level setting persists after reload and is loaded on Settings open", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    // Change thinking level to "medium".
    const thinkingSelect = page.locator("select").filter({ has: page.locator("option[value='medium']") });
    await thinkingSelect.selectOption("medium");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Reload to verify persistence.
    await page.reload();
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await expect(thinkingSelect).toHaveValue("medium", { timeout: 5_000 });
  });

  test("auto-compaction toggle affects subsequent sessions", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Enable auto-compaction.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await page.locator("#auto-compaction").setChecked(true);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Return to Chat and verify we can still send messages (setting is
    // accepted without error, and chat interaction is not disrupted).
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("auto-compaction enabled test");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: auto-compaction enabled test/)).toBeVisible({
      timeout: 10_000,
    });

    // Re-open settings — auto-compaction stays on.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#auto-compaction")).toBeChecked({ timeout: 5_000 });
  });

  test("auto-retry toggle persists to Settings and chat remains functional", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await page.locator("#auto-retry").setChecked(true);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Chat still works after enabling auto-retry.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("auto-retry enabled test");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: auto-retry enabled test/)).toBeVisible({
      timeout: 10_000,
    });

    // Reload verifies persistence.
    await page.reload();
    await waitForWorkerBoot(page);
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#auto-retry")).toBeChecked({ timeout: 5_000 });
  });

  test("API key input shows 'key set' placeholder after saving a key", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });

    // Save a test key.
    const keyInput = page.locator("input[type=password][data-provider=anthropic]");
    await keyInput.fill("sk-ant-test-key-e2e-settings-journey");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Re-open Settings (navigate away and back to trigger re-mount).
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    // The API key input placeholder should now say "key set".
    const updatedInput = page.locator("input[type=password][data-provider=anthropic]");
    await expect(updatedInput).toHaveAttribute("placeholder", /key set/i, { timeout: 5_000 });
  });

  test("model selection survives Settings → Chat → Settings round-trip", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    // Pick claude-opus-4-5 if available, otherwise claude-haiku-4-5.
    const modelSelect = page.locator("#settings-model");
    const modelOptions = await modelSelect.locator("option").evaluateAll(
      (opts: HTMLOptionElement[]) =>
        opts.filter((o) => o.value !== "__custom__").map((o) => o.value),
    );
    const targetModel = modelOptions.includes("claude-opus-4-5")
      ? "claude-opus-4-5"
      : modelOptions[0] ?? "claude-haiku-4-5";

    await modelSelect.selectOption(targetModel);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Navigate to Chat and back.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    // Model is still the one we picked.
    await expect(modelSelect).toHaveValue(targetModel, { timeout: 5_000 });
  });

  test("switching model in settings does not leave the chat input locked or show a spurious compaction banner", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Send one message so there is an active session before the model switch.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("pre-switch message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: pre-switch message/)).toBeVisible({
      timeout: 10_000,
    });
    // Streaming must have fully ended before switching.
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 10_000 });

    // Switch model in settings.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 5_000 });
    await page.locator("#settings-provider").selectOption("anthropic");
    await page.locator("#settings-model").selectOption("claude-haiku-4-5");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Return to Chat.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // Input must NOT be disabled — streaming state must not be stuck.
    await expect(textarea).toBeEnabled({ timeout: 5_000 });

    // No streaming cursor must be present.
    await expect(page.locator(".streaming-cursor")).not.toBeAttached({ timeout: 3_000 });

    // No compaction banner must be visible.
    await expect(page.locator(".compaction-banner")).not.toBeAttached({ timeout: 3_000 });

    // Must be able to send a new message successfully.
    await textarea.fill("post-switch message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: post-switch message/)).toBeVisible({
      timeout: 10_000,
    });
  });

  test("settings save status clears error prefix on success", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toHaveText("Saved.", { timeout: 10_000 });

    // No "Error:" prefix should be present.
    const statusText = await page.locator(".settings-status").textContent();
    expect(statusText).not.toMatch(/Error:/);
  });
});
