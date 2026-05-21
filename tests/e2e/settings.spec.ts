import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("settings persistence", () => {
  test("model selection persists across page reload", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Open settings and select claude-haiku-4-5 from the model dropdown
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    // Wait for the catalog to load (provider dropdown appears after sendListModels resolves)
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 5_000 });
    await page.locator("#settings-model").selectOption("claude-haiku-4-5");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, {
      timeout: 5_000,
    });

    // Reload simulates a fresh worker boot with OPFS data intact
    await page.reload();
    await waitForWorkerBoot(page);

    // Re-open settings — the model should have been loaded from OPFS
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 5_000 });
    await expect(page.locator("#settings-model")).toHaveValue("claude-haiku-4-5", {
      timeout: 5_000,
    });
  });

  test("auto-compaction toggle persists across page reload", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Open settings and toggle auto-compaction on
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    const checkbox = page.locator('#auto-compaction');
    const initialChecked = await checkbox.isChecked();
    await checkbox.setChecked(!initialChecked);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, {
      timeout: 5_000,
    });

    // Reload and verify persistence
    await page.reload();
    await waitForWorkerBoot(page);
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator('#auto-compaction')).toBeChecked({ checked: !initialChecked });
  });

  test("auto-retry toggle persists across page reload", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Open settings and toggle auto-retry on
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    const checkbox = page.locator('#auto-retry');
    const initialChecked = await checkbox.isChecked();
    await checkbox.setChecked(!initialChecked);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, {
      timeout: 5_000,
    });

    // Reload and verify persistence
    await page.reload();
    await waitForWorkerBoot(page);
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator('#auto-retry')).toBeChecked({ checked: !initialChecked });
  });
});
