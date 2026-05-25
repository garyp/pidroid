/**
 * Journey: OAuth / API keys
 *
 * A user goes through the Settings tab to add an API key, sees the model list
 * update, selects a model, and is able to use it. Credential storage is mocked
 * via the Tauri stronghold mock (already in tauri-mock.ts).
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("oauth and api keys journey", () => {
  test("provider list is populated from the live model catalog", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();

    // Provider dropdown appears once sendListModels resolves.
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    // Must have more than one provider (catalog has anthropic, openai, google, …).
    await expect(async () => {
      const count = await page.locator("#settings-provider option").count();
      expect(count).toBeGreaterThan(1);
    }).toPass({ timeout: 10_000 });
  });

  test("selecting a provider populates the model dropdown", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    // Select anthropic provider.
    await page.locator("#settings-provider").selectOption("anthropic");

    // Model dropdown should have models (excluding "Custom…" sentinel).
    const models = await page.locator("#settings-model option").evaluateAll(
      (opts: HTMLOptionElement[]) =>
        opts.filter((o) => o.value !== "__custom__").map((o) => o.value),
    );
    expect(models.length).toBeGreaterThan(0);
  });

  test("typing and saving an API key stores it in AuthStorage", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });

    const testKey = "sk-ant-e2e-journey-api-key-12345";
    const keyInput = page.locator("input[type=password][data-provider=anthropic]");
    await keyInput.fill(testKey);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Verify the key landed in the correct AuthStorage slot via the test seam.
    const stored = await page.evaluate(async () => {
      return await window.__pidroidTest!.getProviderApiKey("anthropic");
    });
    expect(stored).toBe(testKey);
  });

  test("saving an API key then sending a chat message succeeds", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Save a new API key.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });

    await page.locator("input[type=password][data-provider=anthropic]").fill(
      "sk-ant-e2e-after-key-save-test",
    );
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Navigate to Chat and send a message.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("message after key save");
    await page.getByRole("button", { name: "Send" }).click();

    await expect(page.getByText(/Hello! You said: message after key save/)).toBeVisible({
      timeout: 10_000,
    });
  });

  // The E2E Tauri mock always pre-seeds an API key (sk-test-e2e-anthropic-key) at
  // startup, so the placeholder already reads "key set" on initial load. The
  // "initially no key" precondition cannot be satisfied without a full Stronghold
  // wipe. True placeholder-change behaviour is tested via the Android emulator
  // suite with the real Stronghold.
  test.skip("API key input placeholder changes to 'key set' after saving", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });

    // Initially placeholder has no "key set" text.
    const keyInput = page.locator("input[type=password][data-provider=anthropic]");
    const initialPlaceholder = await keyInput.getAttribute("placeholder");
    expect(initialPlaceholder).not.toMatch(/key set/i);

    // Save a key.
    await keyInput.fill("sk-ant-e2e-placeholder-test");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // Navigate away and back to re-mount the Settings view.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    // Placeholder now shows "key set".
    await expect(keyInput).toHaveAttribute("placeholder", /key set/i, { timeout: 5_000 });
  });

  test("model dropdown has a Custom… option for custom model IDs", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    // The "Custom…" option should always be present.
    await expect(page.locator("#settings-model option[value='__custom__']")).toBeAttached({
      timeout: 5_000,
    });
  });

  test("selecting Custom… model option shows a text input for a custom model ID", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    // Pick the Custom… sentinel.
    await page.locator("#settings-model").selectOption("__custom__");

    // A text input for the custom model ID should appear.
    const customInput = page.locator("input[type=text][placeholder*='claude' i], input[type=text][placeholder*='model' i], .settings-row input[type=text]").last();
    await expect(customInput).toBeVisible({ timeout: 5_000 });
  });

  test("Google sign-in section is visible in Settings", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });

    // Google Sign-In section heading.
    await expect(page.getByText(/Google Sign-In/i)).toBeVisible({ timeout: 5_000 });

    // Sign-in button is visible when not signed in.
    await expect(page.locator(".oauth-signin-btn")).toBeVisible({ timeout: 5_000 });
  });

  test("all provider API key inputs appear when catalog loads", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();

    // Wait for anthropic and openai — both are always in the built-in catalog.
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });
    await expect(page.locator("input[type=password][data-provider=openai]")).toBeVisible({
      timeout: 10_000,
    });

    // More than 2 providers should appear.
    await expect(async () => {
      const count = await page.locator("input[type=password]").count();
      expect(count).toBeGreaterThan(2);
    }).toPass({ timeout: 10_000 });
  });
});
