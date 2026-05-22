/**
 * E2E test for the SettingsView API key save → AuthStorage round trip.
 *
 * Covers the original bug: API keys saved in Settings were written to the wrong
 * Stronghold slot (credentials/<provider>) and were invisible to the agent worker's
 * ModelRegistry (which reads from auth-storage/json-blob). The fix routes key saves
 * through client.sendSetProviderApiKey() → Pi RPC → AuthStorage.
 *
 * Also verifies:
 *   - Provider dropdown is sourced from the live model catalog (not a hardcoded list)
 *   - Model dropdown is populated after picking a provider
 *   - The saved key is readable back via window.__pidroidTest.getProviderApiKey()
 *     (same slot ModelRegistry reads from)
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("settings — API key save round trip", () => {
  test("provider dropdown shows more than 5 providers from the model catalog", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();

    // Wait for catalog load — options are rendered asynchronously after
    // sendListModels resolves. We wait until the select has more than 1 option
    // (the first option appears as soon as any provider is available).
    await expect(async () => {
      const count = await page.locator("#settings-provider option").count();
      expect(count).toBeGreaterThan(5);
    }).toPass({ timeout: 10_000 });
  });

  test("model dropdown is populated after picking a provider", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    // Wait for catalog to load (providers appear after sendListModels resolves)
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });

    // Pick anthropic (or whatever first option is available)
    await page.locator("#settings-provider").selectOption("anthropic");

    // Model dropdown should now have options (excluding the "Custom…" sentinel)
    const modelOptions = await page.locator("#settings-model option").evaluateAll(
      (opts: HTMLOptionElement[]) =>
        opts.filter((o) => o.value !== "__custom__").map((o) => o.value),
    );
    expect(modelOptions.length).toBeGreaterThan(0);
    // All shown options should be anthropic models
    for (const id of modelOptions) {
      // anthropic model ids contain "claude"
      expect(id).toMatch(/claude/i);
    }
  });

  test("typing an API key, saving, and verifying it lands in AuthStorage", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    // Wait for catalog to load
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });

    // Pick anthropic as the active model provider
    await page.locator("#settings-provider").selectOption("anthropic");

    // The anthropic API key field — use data-provider selector
    const keyInput = page.locator("input[type=password][data-provider=anthropic]");
    await expect(keyInput).toBeVisible({ timeout: 5_000 });

    // Type a test API key
    const testKey = "sk-ant-e2e-test-round-trip-key";
    await keyInput.fill(testKey);

    // Save
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, {
      timeout: 10_000,
    });

    // Verify the key was actually stored in AuthStorage (the slot ModelRegistry reads from).
    // This is the core regression test: the original bug stored to credentials/<provider>
    // (wrong slot); sendSetProviderApiKey stores to auth-storage/json-blob (correct slot).
    const storedKey = await page.evaluate(async () => {
      return await window.__pidroidTest!.getProviderApiKey("anthropic");
    });

    expect(storedKey).toBe(testKey);
  });

  test("status shows exactly 'Saved.' after a successful save (no extra Error: prefix)", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    // Wait for catalog to load
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });

    await page.getByRole("button", { name: "Save" }).click();
    // Use toHaveText (which polls) rather than .textContent() (which snapshots
    // the current value once). After the un-gating fix at 908ee95, Save does
    // four sequential RPC awaits (set_model + setThinkingLevel + setAutoCompaction
    // + setAutoRetry) and can race the snapshot.
    await expect(page.locator(".settings-status")).toHaveText("Saved.", {
      timeout: 10_000,
    });
    // Ensure no stray "Error: Error:" prefix accumulated
    const statusText = await page.locator(".settings-status").textContent();
    expect(statusText).not.toMatch(/Error:/);
  });
});
